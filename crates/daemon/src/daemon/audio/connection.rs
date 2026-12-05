//! One `PulseAudio` native-protocol connection over `UnixStream`.

use std::future::{self, Future, poll_fn};
use std::path::Path;
use std::pin::pin;
use std::task::Poll;
use std::time::Duration;

use pods_core::policy::audio::AUDIO_CALL_TIMEOUT_MS;
use pods_core::state::State;
use tokio::net::UnixStream;
use tokio::sync::watch;
use tokio::time::timeout;

use super::wire::protocol::{AuthParams, Command, Prop, Props, SubscriptionMask, SuspendParams};
use super::wire::{
    self, Frame, Malformed, Message, PROTOCOL_VERSION, read_frame, take_frame, write_frame,
};
use super::{CLIENT_NAME, COOKIE_LENGTH, EVENTS, Lost};

/// One connection past its opening exchange.
pub(in crate::daemon::audio) struct Connection {
    pub(super) stream: UnixStream,
    pub(super) seq: u32,
    pub(super) pending: Vec<u8>,
}

impl Connection {
    /// Connects, authorises, names the client and subscribes, each step within the call timeout.
    pub(super) async fn open(socket: &Path) -> Result<Self, Lost> {
        Self::open_with(socket, EVENTS).await
    }

    pub(super) async fn open_with(socket: &Path, events: SubscriptionMask) -> Result<Self, Lost> {
        let stream = within(async { Ok(UnixStream::connect(socket).await?) }).await?;
        let mut connection = Self {
            stream,
            seq: 0,
            pending: Vec::new(),
        };
        // Before the subscription no event can come.
        let mut stale = SubscriptionMask::empty();
        let auth = Command::Auth(AuthParams {
            version: PROTOCOL_VERSION,
            cookie: vec![0; COOKIE_LENGTH],
            ..AuthParams::default()
        });
        let granted = connection
            .call(&auth, &mut stale, wire::auth_version)
            .await?;
        if granted < PROTOCOL_VERSION {
            return Err(Lost::OldProtocol(granted));
        }
        let mut name = Props::new();
        name.set(Prop::ApplicationName, CLIENT_NAME);
        let named = Command::SetClientName(name);
        connection.call(&named, &mut stale, |_| Ok(())).await?;
        let subscribe = Command::Subscribe(events);
        connection.call(&subscribe, &mut stale, |_| Ok(())).await?;
        Ok(connection)
    }

    pub(super) async fn suspend(
        &mut self,
        index: u32,
        suspend: bool,
        stale: &mut SubscriptionMask,
    ) -> Result<(), Lost> {
        let command = Command::SuspendSink(SuspendParams {
            device_index: Some(index),
            device_name: None,
            suspend,
        });
        self.call(&command, stale, |_| Ok(())).await
    }

    /// As `next_event`, ended also by the source's name moving from the `read` one, which no event of the server tells.
    pub(super) async fn changed(
        &mut self,
        state: &mut watch::Receiver<State>,
        read: &str,
    ) -> Result<SubscriptionMask, Lost> {
        let mut renamed = pin!(async {
            let moved = state.wait_for(|state| state.mic_source() != read);
            let hub_gone = moved.await.is_err();
            // corner: the daemon is stopping, so the name moves no more
            if hub_gone {
                future::pending::<()>().await;
            }
        });
        let mut event = pin!(self.next_event());
        poll_fn(|context| {
            if renamed.as_mut().poll(context).is_ready() {
                return Poll::Ready(Ok(SubscriptionMask::SOURCE));
            }
            event.as_mut().poll(context)
        })
        .await
    }

    /// Waits for an event or the loss, folding in any other events already buffered with it.
    pub(super) async fn next_event(&mut self) -> Result<SubscriptionMask, Lost> {
        let mut changed = SubscriptionMask::empty();
        loop {
            let frame = if changed.is_empty() {
                read_frame(&mut self.stream, &mut self.pending).await?
            } else if let Some(frame) = take_frame(&mut self.pending)? {
                frame
            } else {
                return Ok(changed);
            };
            match wire::message(&frame)? {
                Message::Event(event) => changed |= event.unwrap_or(EVENTS),
                Message::Other => {}
                Message::Reply { seq, .. } | Message::Refused { seq, .. } => {
                    return Err(Lost::Unasked(seq));
                }
            }
        }
    }

    /// Sends `command` and reads to its answer within the call timeout, an event meanwhile marking `stale`.
    pub(super) async fn call<T>(
        &mut self,
        command: &Command,
        stale: &mut SubscriptionMask,
        parse: impl FnOnce(&[u8]) -> Result<T, Malformed>,
    ) -> Result<T, Lost> {
        let seq = self.seq;
        self.seq = self.seq.wrapping_add(1);
        within(async {
            write_frame(&mut self.stream, &Frame::request(seq, command)?).await?;
            loop {
                let frame = read_frame(&mut self.stream, &mut self.pending).await?;
                match wire::message(&frame)? {
                    Message::Event(event) => *stale |= event.unwrap_or(EVENTS),
                    Message::Other => {}
                    Message::Reply {
                        seq: answered,
                        body,
                    } if answered == seq => {
                        return Ok(parse(body)?);
                    }
                    Message::Refused {
                        seq: answered,
                        code,
                    } if answered == seq => {
                        let command = command.tag();
                        return Err(Lost::Refused { command, code });
                    }
                    Message::Reply { seq: answered, .. }
                    | Message::Refused { seq: answered, .. } => {
                        return Err(Lost::Unasked(answered));
                    }
                }
            }
        })
        .await
    }
}

async fn within<T>(work: impl Future<Output = Result<T, Lost>>) -> Result<T, Lost> {
    timeout(Duration::from_millis(AUDIO_CALL_TIMEOUT_MS), work)
        .await
        .unwrap_or(Err(Lost::Timeout))
}
