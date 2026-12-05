//! Reads the followed device's sink, capture clients and card profile, applies sink requests and selects the default source.

mod connection;
mod playback;
mod streams;
mod volume;
mod wire;

use std::convert::Infallible;
use std::ffi::CStr;
use std::fmt;
use std::future::{self, poll_fn};
use std::io;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::task::{Context, Poll};
use std::time::Duration;

use connection::Connection;
use playback::PlaybackWatcher;
use pods_core::policy::audio::{
    AUDIO_CALL_TIMEOUT_MS, AudioFact, AudioRequest, PlaybackStream, RESTORE_HOLD_MS, RestoreId,
    SinkFact, SinkState, VolumeStamp, card_name, sink_prefix,
};
use pods_proto::addr::BdAddr;
use tokio::sync::mpsc::{self, error::TrySendError};
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep, timeout};

use super::link::{Input, STOP_WAIT_MS};
use super::log;
use pods_core::state::State;
use volume::{Observed, VolumeWrite, Volumes};
use wire::protocol::{Command, CommandTag, PulseError, SubscriptionMask};
use wire::{Malformed, PROTOCOL_VERSION};

/// The driver asks once per link signal, and the adapter takes each request at once.
pub(super) const REQUEST_QUEUE: usize = 8;

/// The Bluetooth link and its card's `PipeWire` object ID.
pub(super) type CardId = (BdAddr, u32);

/// A restarted server is read again within 10 s, so the largest gap is 5 s, which repeats; runs only while a device is followed.
pub(super) const AUDIO_RETRY_MS: [u64; 5] = [250, 500, 1000, 2000, 5000];

/// Where `libpulse` finds the server, under the runtime directory.
const SOCKET: &str = "pulse/native";

/// What `pactl list clients` shows.
const CLIENT_NAME: &CStr = c"pods";

/// The cookie's length in the auth request; `PipeWire`'s pulse server does not check its bytes.
const COOKIE_LENGTH: usize = 256;

const NO_ENTITY: u32 = PulseError::NoEntity.number();

/// The sink and default refreshed for a queued volume write.
const VOLUME_REFRESH: SubscriptionMask = SubscriptionMask::SINK.union(SubscriptionMask::SERVER);

/// Subscription changes that can alter whether a capture stream is active.
const CAPTURE_EVENTS: SubscriptionMask =
    SubscriptionMask::SOURCE.union(SubscriptionMask::SOURCE_OUTPUT);

/// Facilities read by the follower on this connection.
const EVENTS: SubscriptionMask = VOLUME_REFRESH
    .union(CAPTURE_EVENTS)
    .union(SubscriptionMask::SINK_INPUT)
    .union(SubscriptionMask::CLIENT)
    .union(SubscriptionMask::CARD);

const QUEUE_FULL: &str = "audio: request queue full";

const ADAPTER_GONE: &str = "audio: the adapter has ended; request dropped";

const RESTORE_SKIPPED_LINE: &str = "mic: restore skipped, sink suspended";

const RESTORE_HEADSET_LINE: &str = "mic: restore skipped, headset profile active";

const RESTORE_OWED_LINE: &str = "mic: restore owed, no audio server";

/// The one place the queue's bound is set.
pub(super) fn queue() -> (mpsc::Sender<AudioRequest>, mpsc::Receiver<AudioRequest>) {
    mpsc::channel(REQUEST_QUEUE)
}

/// Queues `request` without waiting; a full queue or an ended adapter drops it with a log line.
pub(super) fn offer(requests: &mpsc::Sender<AudioRequest>, request: AudioRequest) {
    match requests.try_send(request) {
        Ok(()) => {}
        Err(TrySendError::Full(_)) => log(QUEUE_FULL),
        // The adapter ends on its own only after the driver, so a live driver sees this only after a panic.
        Err(TrySendError::Closed(_)) => log(ADAPTER_GONE),
    }
}

/// Follows each device a request names until the driver drops the queue, which closes the socket; `state` names the microphone's source.
pub(super) async fn run(
    inputs: mpsc::Sender<Input>,
    mut requests: mpsc::Receiver<AudioRequest>,
    runtime_dir: PathBuf,
    state: watch::Receiver<State>,
    card_id: watch::Sender<Option<CardId>>,
) {
    let socket = runtime_dir.join(SOCKET);
    let mut followed = None;
    let mut watch_playback = false;
    let mut saved = Vec::new();
    loop {
        let request = match (followed, watch_playback) {
            (None, false) => requests.recv().await,
            (None, true) => {
                PlaybackWatcher::new(&inputs, &mut requests)
                    .run(&socket)
                    .await
            }
            (Some(device), _) => {
                let mut session = Follower::new(
                    &inputs,
                    &mut requests,
                    device,
                    state.clone(),
                    &card_id,
                    &mut watch_playback,
                );
                session.volume.saved = saved;
                let Left::Request(request) = session.follow(&socket).await;
                saved = session.volume.saved;
                request
            }
        };
        match request {
            Some(AudioRequest::Follow(device)) => followed = device,
            Some(AudioRequest::WatchPlayback(watch)) => watch_playback = watch,
            // Nothing is followed, so no sink is left to restore.
            Some(AudioRequest::Restore(id)) => {
                if inputs
                    .send(Input::Audio(AudioFact::Restored(id)))
                    .await
                    .is_err()
                {
                    return;
                }
            }
            Some(
                AudioRequest::CancelRestore
                | AudioRequest::RoutePlayback { .. }
                | AudioRequest::SetVolume(..)
                | AudioRequest::RestoreVolume(..),
            ) => {}
            None => return,
        }
    }
}

/// Ends the adapter inside `STOP_WAIT_MS` once the driver is gone, aborting one still running.
pub(super) async fn stop(mut adapter: JoinHandle<()>) {
    match timeout(Duration::from_millis(STOP_WAIT_MS), &mut adapter).await {
        Ok(Ok(())) => {}
        Ok(Err(ended)) => log(&format!("audio: the adapter ended abnormally: {ended}")),
        Err(_) => {
            log(&format!(
                "audio: the adapter did not stop within {STOP_WAIT_MS} ms; aborting it"
            ));
            adapter.abort();
            // Awaited so the socket is closed first; the result is only the cancellation.
            drop(adapter.await);
        }
    }
}

/// Why a connection ended, for the one log line an outage gets.
#[derive(Debug)]
enum Lost {
    Io(io::Error),
    Malformed(Malformed),
    Timeout,
    Refused { command: CommandTag, code: u32 },
    OldProtocol(u16),
    Unasked(u32),
}

impl fmt::Display for Lost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "{error}"),
            Self::Malformed(malformed) => write!(f, "{malformed}"),
            Self::Timeout => write!(f, "no answer within {AUDIO_CALL_TIMEOUT_MS} ms"),
            Self::Refused { command, code } => {
                write!(f, "it refused {command:?} with error {code}")
            }
            Self::OldProtocol(version) => {
                write!(f, "it speaks protocol {version}, below {PROTOCOL_VERSION}")
            }
            Self::Unasked(seq) => write!(f, "an answer to request {seq}, which nothing waits for"),
        }
    }
}

impl From<io::Error> for Lost {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<Malformed> for Lost {
    fn from(malformed: Malformed) -> Self {
        Self::Malformed(malformed)
    }
}

/// What ends a connection, or the wait for the next one, other than the server's loss.
enum Left {
    /// A device to follow or none, or `None` when the driver dropped the queue.
    Request(Option<AudioRequest>),
}

enum Ended {
    Left(Left),
    Lost(Lost),
}

impl From<Left> for Ended {
    fn from(left: Left) -> Self {
        Self::Left(left)
    }
}

impl From<Lost> for Ended {
    fn from(lost: Lost) -> Self {
        Self::Lost(lost)
    }
}

/// A restore the driver asked for: `Asked` waits for its answer, `Resuming` too with its resume left to the next connection, and `Owed` was answered while the server was down and is done once it is back.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Restore {
    Clear,
    Asked(RestoreId),
    Resuming(RestoreId),
    Owed,
}

/// Requests that use the connection stay here until the current read ends.
struct Requests<'a> {
    queue: &'a mut mpsc::Receiver<AudioRequest>,
    watch_playback: &'a mut bool,
    restore: Restore,
    volume: Option<VolumeWrite>,
    route: Option<Vec<u32>>,
}

impl Requests<'_> {
    fn poll_next(&mut self, context: &mut Context<'_>) -> Poll<Option<AudioRequest>> {
        // Finish this write before taking another request, including an end of the queue at shutdown.
        if self.volume.is_some() || self.route.is_some() {
            return Poll::Pending;
        }
        loop {
            match self.queue.poll_recv(context) {
                Poll::Ready(Some(AudioRequest::WatchPlayback(watch))) => {
                    *self.watch_playback = watch;
                }
                Poll::Ready(Some(AudioRequest::RoutePlayback { streams })) => {
                    self.route = Some(streams);
                    return Poll::Pending;
                }
                Poll::Ready(Some(AudioRequest::Restore(id))) => self.restore = Restore::Asked(id),
                Poll::Ready(Some(AudioRequest::CancelRestore)) => self.restore = Restore::Clear,
                Poll::Ready(Some(
                    ref request @ (AudioRequest::SetVolume(..) | AudioRequest::RestoreVolume(..)),
                )) => {
                    self.volume = VolumeWrite::queued(request);
                    return Poll::Pending;
                }
                Poll::Ready(request) => return Poll::Ready(request),
                Poll::Pending => return Poll::Pending,
            }
        }
    }

    /// Runs `work` with requests taken first, so a new one never waits on the connection it replaces.
    async fn watched<T>(
        &mut self,
        work: impl Future<Output = Result<T, Lost>>,
    ) -> Result<T, Ended> {
        let mut work = pin!(work);
        poll_fn(|context| {
            if let Poll::Ready(request) = self.poll_next(context) {
                return Poll::Ready(Err(Ended::Left(Left::Request(request))));
            }
            work.as_mut().poll(context).map_err(Ended::Lost)
        })
        .await
    }

    /// As `watched` for a wait that holds nothing, which a pending write ends with `None`.
    async fn waited<T>(&mut self, work: impl Future<Output = T>) -> Result<Option<T>, Left> {
        let mut work = pin!(work);
        poll_fn(|context| {
            if let Poll::Ready(request) = self.poll_next(context) {
                return Poll::Ready(Err(Left::Request(request)));
            }
            if self.volume.is_some()
                || self.route.is_some()
                || matches!(self.restore, Restore::Asked(_))
            {
                return Poll::Ready(Ok(None));
            }
            work.as_mut().poll(context).map(|done| Ok(Some(done)))
        })
        .await
    }
}

/// One device followed: its connections, one after another, and what was told of them.
struct Follower<'a> {
    inputs: &'a mpsc::Sender<Input>,
    requests: Requests<'a>,
    device: BdAddr,
    /// Never logged: it holds the device's address.
    prefix: Vec<u8>,
    /// Never logged: it holds the device's address.
    card: Vec<u8>,
    card_id: &'a watch::Sender<Option<CardId>>,
    told: Told,
    volume: Volumes,
    /// Attempts failed since the server was last read, which picks the step of the ladder.
    misses: usize,
    up: bool,
    /// A suspend sent and not yet undone, which the next connection resumes.
    suspended: bool,
    state: watch::Receiver<State>,
    recording: streams::Recording,
    hint: bool,
    headset: Option<bool>,
    /// Whether the device's card was in the last list read on this connection.
    listed: Option<bool>,
    playback_told: Option<Vec<PlaybackStream>>,
}

impl<'a> Follower<'a> {
    fn new(
        inputs: &'a mpsc::Sender<Input>,
        queue: &'a mut mpsc::Receiver<AudioRequest>,
        device: BdAddr,
        state: watch::Receiver<State>,
        card_id: &'a watch::Sender<Option<CardId>>,
        watch_playback: &'a mut bool,
    ) -> Self {
        Self {
            inputs,
            requests: Requests {
                queue,
                watch_playback,
                restore: Restore::Clear,
                volume: None,
                route: None,
            },
            device,
            prefix: sink_prefix(device).into_bytes(),
            card: card_name(device).into_bytes(),
            card_id,
            told: Told::Nothing,
            volume: Volumes::default(),
            misses: 0,
            up: false,
            suspended: false,
            state,
            recording: streams::Recording::default(),
            hint: false,
            headset: None,
            listed: None,
            playback_told: None,
        }
    }

    /// Ends at a request for another device or for none; one for this device again, which every link up sends, keeps the restore and the suspend and only dials again.
    async fn follow(&mut self, socket: &Path) -> Left {
        let again = Some(AudioRequest::Follow(Some(self.device)));
        let mut default_source_attempted = false;
        loop {
            let left = match self.serve(socket, &mut default_source_attempted).await {
                Err(Ended::Left(left)) => left,
                Err(Ended::Lost(lost)) => match self.retry(lost).await {
                    Ok(()) => continue,
                    Err(left) => left,
                },
            };
            self.publish_card_id(None);
            match left {
                // The driver forgot the sink at the link's up, so it is told again even when unchanged.
                Left::Request(request) if request == again => {
                    self.told = Told::Nothing;
                    self.playback_told = None;
                    self.volume.reset_stamp();
                    default_source_attempted = false;
                }
                Left::Request(_) => return left,
            }
        }
    }

    /// Tells the loss once an outage, answers a restore asked meanwhile as owed unless its suspend went out, and waits out the ladder's step.
    async fn retry(&mut self, lost: Lost) -> Result<(), Left> {
        self.publish_card_id(None);
        if self.misses == 0 {
            log(&format!("audio: the audio server is down: {lost}"));
        }
        if std::mem::take(&mut self.up) || self.misses == 0 {
            // The next connection reads the sink afresh, so it is told again even when unchanged.
            self.told = Told::Nothing;
            self.playback_told = None;
            self.volume.reset_stamp();
            self.recording = streams::Recording::default();
            self.hint = false;
            self.tell(AudioFact::Down).await;
        }
        let [.., longest] = AUDIO_RETRY_MS;
        let wait = AUDIO_RETRY_MS.get(self.misses).copied().unwrap_or(longest);
        let mut step = pin!(sleep(Duration::from_millis(wait)));
        loop {
            // The policy chooses any recovery write after it hears the next sink reading.
            self.requests.volume = None;
            self.requests.route = None;
            if let Restore::Asked(id) = self.requests.restore {
                if self.suspended {
                    self.requests.restore = Restore::Resuming(id);
                } else {
                    log(RESTORE_OWED_LINE);
                    self.requests.restore = Restore::Owed;
                    self.tell(AudioFact::Restored(id)).await;
                }
            }
            if self.requests.waited(step.as_mut()).await?.is_some() {
                break;
            }
        }
        self.misses = self.misses.saturating_add(1);
        Ok(())
    }

    /// One connection from its connect to its loss; events arriving during a refresh mark what the next refresh needs.
    async fn serve(
        &mut self,
        socket: &Path,
        default_source_attempted: &mut bool,
    ) -> Result<Infallible, Ended> {
        let mut connection = self.requests.watched(Connection::open(socket)).await?;
        self.headset = None;
        self.listed = None;
        self.playback_told = None;
        let mut stale = EVENTS;
        let mut read = false;
        let mut default_sink = None;
        let mut sink_name: Option<Vec<u8>> = None;
        let mut sink: Option<SinkFact> = None;
        let mut playback: Vec<PlaybackStream> = Vec::new();

        let mut capture = streams::CaptureList::new(default_source_attempted);
        loop {
            let refresh = self
                .next_refresh(&mut connection, &capture.name, &mut stale)
                .await?;
            stale = SubscriptionMask::empty();
            if refresh.contains(SubscriptionMask::SERVER) {
                let default = connection.call(&Command::GetServerInfo, &mut stale, |body| {
                    Ok(wire::default_sink(body)?.map(<[u8]>::to_vec))
                });
                default_sink = self.requests.watched(default).await?;
            }
            let mut observed = Observed::Unchanged;
            if refresh.intersects(SubscriptionMask::SERVER | SubscriptionMask::SINK) {
                let listed = connection.call(&Command::GetSinkInfoList, &mut stale, |body| {
                    volume::device_sink(body, &self.prefix, default_sink.as_deref())
                });
                let listed = self.requests.watched(listed).await?;
                if sink.is_some_and(|last| {
                    Some(last.index) != listed.as_ref().map(|next| next.fact.index)
                }) {
                    self.volume.reset_stamp();
                }
                sink_name = listed.as_ref().map(|reading| reading.name.clone());
                sink = listed.as_ref().map(|reading| SinkFact {
                    volume_stamp: self.volume.stamp,
                    ..reading.fact
                });
                let capture_current = !(refresh | stale).intersects(CAPTURE_EVENTS);
                let default_current = !stale.contains(SubscriptionMask::SERVER);
                let lowering = self.requests.volume.is_some_and(VolumeWrite::is_lowering);
                // A new duck waits for fresh capture activity and a current default sink.
                if !lowering || (capture_current && default_current) {
                    if lowering && self.recording.active {
                        self.requests.volume = None;
                    }
                    observed = self
                        .volume
                        .apply(
                            self.device,
                            &mut self.requests.volume,
                            &mut connection,
                            listed.as_ref(),
                            &mut stale,
                        )
                        .await?;
                }
            }
            if !read {
                self.tell(AudioFact::Up).await;
                self.up = true;
            }
            let headset = self
                .refresh_capture(&mut connection, refresh, &mut stale)
                .await?;
            if !read {
                read = true;
                self.misses = 0;
            }
            self.publish_sink_state(&mut sink, observed).await;
            // Lift a block only after the current want and sink are known.
            if !headset {
                self.tell_headset(false).await;
            }
            self.restore(&mut connection, sink, &mut stale).await?;
            self.refresh_recorders(&mut connection, refresh, &mut stale, &mut capture, sink)
                .await?;
            if refresh.contains(SubscriptionMask::SINK_INPUT) {
                playback = self.refresh_playback(&mut connection, &mut stale).await?;
            }
            self.route_requested(
                &mut connection,
                sink,
                sink_name.as_deref(),
                &playback,
                &mut default_sink,
                &mut stale,
            )
            .await?;
        }
    }

    async fn publish_sink_state(&mut self, sink: &mut Option<SinkFact>, observed: Observed) {
        if matches!(observed, Observed::Adjusted) {
            self.tell(AudioFact::VolumeAdjusted).await;
        }
        if let Observed::Skipped(stamp) = observed {
            self.tell(AudioFact::VolumeSkipped(stamp)).await;
        }
        let confirmed = matches!(observed, Observed::Publish | Observed::Skipped(_));
        if confirmed && let Some(sink) = sink {
            // This sample settles a restore without a later write changing it.
            sink.volume_stamp = self.volume.stamp;
        }
        if confirmed || self.told != Told::Sink(sink.map(unstamped)) {
            self.told = Told::Sink(sink.map(unstamped));
            self.tell(AudioFact::Sink(*sink)).await;
        }
    }

    async fn next_refresh(
        &mut self,
        connection: &mut Connection,
        capture_name: &str,
        stale: &mut SubscriptionMask,
    ) -> Result<SubscriptionMask, Ended> {
        let change = if stale.is_empty() {
            let changed = connection.changed(&mut self.state, capture_name);
            self.requests.waited(changed).await?
        } else {
            self.requests.waited(future::ready(Ok(*stale))).await?
        };
        Ok(change.transpose()?.unwrap_or_else(|| {
            if self.requests.volume.is_some() && !matches!(self.requests.restore, Restore::Asked(_))
            {
                *stale | VOLUME_REFRESH
            } else if self.requests.route.is_some()
                && !matches!(self.requests.restore, Restore::Asked(_))
            {
                *stale | VOLUME_REFRESH | SubscriptionMask::SINK_INPUT
            } else {
                EVENTS
            }
        }))
    }

    fn publish_card_id(&self, device_id: Option<u32>) {
        let next = device_id.map(|id| (self.device, id));
        self.card_id.send_if_modified(|card_id| {
            if *card_id == next {
                return false;
            }
            *card_id = next;
            true
        });
    }

    async fn refresh_capture(
        &mut self,
        connection: &mut Connection,
        refresh: SubscriptionMask,
        stale: &mut SubscriptionMask,
    ) -> Result<bool, Ended> {
        let headset = if refresh.contains(SubscriptionMask::CARD) {
            let listed = connection.call(&Command::GetCardInfoList, stale, |body| {
                wire::cards(body, &self.card, self.device)
            });
            let cards = self.requests.watched(listed).await?;
            self.publish_card_id(cards.device_id);
            if self.listed != Some(cards.listed) {
                self.listed = Some(cards.listed);
                self.tell(AudioFact::Card(cards.listed)).await;
            }
            cards.headset
        } else {
            self.headset.unwrap_or_default()
        };
        let hint = if refresh.contains(SubscriptionMask::CLIENT) {
            let listed =
                connection.call(&Command::GetClientInfoList, stale, wire::wants_fast_capture);
            self.requests.watched(listed).await?
        } else {
            self.hint
        };
        // Apply a new block before a want.
        if headset {
            self.tell_headset(true).await;
        }
        if self.hint != hint {
            self.hint = hint;
            self.tell(AudioFact::Hint(hint)).await;
        }
        Ok(headset)
    }

    /// Skips restores under a headset profile and takes no request between a suspend and its resume.
    async fn restore(
        &mut self,
        connection: &mut Connection,
        sink: Option<SinkFact>,
        stale: &mut SubscriptionMask,
    ) -> Result<(), Ended> {
        if self.requests.restore == Restore::Clear && !self.suspended {
            return Ok(());
        }
        let owed = self.requests.restore != Restore::Clear;
        let is_suspended = |state| state == SinkState::Suspended;
        match sink {
            _ if self.headset == Some(true) => log(RESTORE_HEADSET_LINE),
            Some(SinkFact { index, state, .. })
                if (owed && !is_suspended(state)) || (self.suspended && is_suspended(state)) =>
            {
                let began = Instant::now();
                let restored = async {
                    if !is_suspended(state) {
                        self.suspended = true;
                        connection.suspend(index, true, stale).await?;
                        if state == SinkState::Running {
                            sleep(Duration::from_millis(RESTORE_HOLD_MS)).await;
                        }
                    }
                    connection.suspend(index, false, stale).await
                }
                .await;
                match restored {
                    Ok(()) => {
                        let took = began.elapsed().as_millis();
                        log(&format!("mic: restore done in {took} ms"));
                    }
                    // The sink vanished since it was read, so refresh and settle as for a missing sink.
                    Err(Lost::Refused {
                        command: CommandTag::SuspendSink,
                        code: NO_ENTITY,
                    }) => *stale |= SubscriptionMask::SINK,
                    Err(lost) => return Err(lost.into()),
                }
            }
            Some(_) if owed => log(RESTORE_SKIPPED_LINE),
            _ => {}
        }
        self.suspended = false;
        let asked = match self.requests.restore {
            Restore::Asked(id) | Restore::Resuming(id) => Some(id),
            Restore::Clear | Restore::Owed => None,
        };
        self.requests.restore = Restore::Clear;
        if let Some(id) = asked {
            self.tell(AudioFact::Restored(id)).await;
        }
        Ok(())
    }

    async fn tell_headset(&mut self, headset: bool) {
        if self.headset != Some(headset) {
            self.headset = Some(headset);
            self.tell(AudioFact::Headset(headset)).await;
        }
    }

    async fn tell(&self, fact: AudioFact) {
        // A closed input must still let the request queue deliver the shutdown volume write.
        self.inputs.send(Input::Audio(fact)).await.ok();
    }
}

fn unstamped(sink: SinkFact) -> SinkFact {
    SinkFact {
        volume_stamp: VolumeStamp::default(),
        ..sink
    }
}

/// The last sink fact sent, so an unchanged one is not sent again.
#[derive(PartialEq, Eq)]
enum Told {
    Nothing,
    Sink(Option<SinkFact>),
}

#[cfg(test)]
mod tests;
