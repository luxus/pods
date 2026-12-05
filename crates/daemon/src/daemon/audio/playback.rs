//! Watches desktop playback streams while idle and routes playback to AirPods on takeover.

use std::convert::Infallible;
use std::ffi::CString;
use std::future::{Future, poll_fn};
use std::path::Path;
use std::pin::pin;
use std::task::Poll;
use std::time::Duration;

use pods_core::policy::audio::{AudioFact, AudioRequest, PlaybackStream, SinkFact};
use tokio::sync::mpsc;
use tokio::time::sleep;

use super::super::link::Input;
use super::super::log;
use super::wire;
use super::wire::protocol::{Command, CommandTag, MoveSinkInputParams, SubscriptionMask};
use super::{AUDIO_RETRY_MS, Connection, Ended, Follower, Left, Lost, NO_ENTITY};

/// Watches desktop playback streams when no device link is followed yet.
pub(super) struct PlaybackWatcher<'a> {
    inputs: &'a mpsc::Sender<Input>,
    queue: &'a mut mpsc::Receiver<AudioRequest>,
    misses: usize,
    told: Option<Vec<PlaybackStream>>,
}

impl<'a> PlaybackWatcher<'a> {
    pub(super) fn new(
        inputs: &'a mpsc::Sender<Input>,
        queue: &'a mut mpsc::Receiver<AudioRequest>,
    ) -> Self {
        Self {
            inputs,
            queue,
            misses: 0,
            told: None,
        }
    }

    pub(super) async fn run(&mut self, socket: &Path) -> Option<AudioRequest> {
        loop {
            match self.serve(socket).await {
                Err(Ended::Left(Left::Request(request))) => return request,
                Err(Ended::Lost(lost)) => {
                    if let Some(request) = self.wait_retry(lost).await {
                        return request;
                    }
                }
            }
        }
    }

    async fn serve(&mut self, socket: &Path) -> Result<Infallible, Ended> {
        let mut connection = self
            .watched(Connection::open_with(socket, SubscriptionMask::SINK_INPUT))
            .await?;
        let mut stale = SubscriptionMask::SINK_INPUT;
        loop {
            let refresh = if stale.is_empty() {
                self.watched(connection.next_event()).await?
            } else {
                stale
            };
            stale = SubscriptionMask::empty();
            if refresh.contains(SubscriptionMask::SINK_INPUT) {
                let streams = connection.call(&Command::GetSinkInputInfoList, &mut stale, |body| {
                    wire::playback_streams(body)
                });
                let streams = self.watched(streams).await?;
                self.misses = 0;
                if self.told.as_ref() != Some(&streams) {
                    self.told = Some(streams.clone());
                    self.inputs
                        .send(Input::Audio(AudioFact::Playback(streams)))
                        .await
                        .ok();
                }
            }
        }
    }

    async fn watched<T>(
        &mut self,
        work: impl Future<Output = Result<T, Lost>>,
    ) -> Result<T, Ended> {
        let mut work = pin!(work);
        poll_fn(|context| {
            loop {
                match self.queue.poll_recv(context) {
                    Poll::Ready(Some(AudioRequest::Restore(id))) => {
                        drop(self.inputs.try_send(Input::Audio(AudioFact::Restored(id))));
                    }
                    Poll::Ready(Some(
                        AudioRequest::Follow(None)
                        | AudioRequest::WatchPlayback(true)
                        | AudioRequest::CancelRestore
                        | AudioRequest::RoutePlayback { .. }
                        | AudioRequest::SetVolume(..)
                        | AudioRequest::RestoreVolume(..),
                    )) => {}
                    Poll::Ready(request) => {
                        return Poll::Ready(Err(Ended::Left(Left::Request(request))));
                    }
                    Poll::Pending => break,
                }
            }
            work.as_mut().poll(context).map_err(Ended::Lost)
        })
        .await
    }

    async fn wait_retry(&mut self, lost: Lost) -> Option<Option<AudioRequest>> {
        if self.misses == 0 {
            log(&format!("audio: playback watcher paused: {lost}"));
        }
        let [.., longest] = AUDIO_RETRY_MS;
        let wait = AUDIO_RETRY_MS.get(self.misses).copied().unwrap_or(longest);
        self.misses = self.misses.saturating_add(1);
        let mut step = pin!(sleep(Duration::from_millis(wait)));
        poll_fn(|context| {
            loop {
                match self.queue.poll_recv(context) {
                    Poll::Ready(Some(AudioRequest::Restore(id))) => {
                        drop(self.inputs.try_send(Input::Audio(AudioFact::Restored(id))));
                    }
                    Poll::Ready(Some(
                        AudioRequest::Follow(None)
                        | AudioRequest::WatchPlayback(true)
                        | AudioRequest::CancelRestore
                        | AudioRequest::RoutePlayback { .. }
                        | AudioRequest::SetVolume(..)
                        | AudioRequest::RestoreVolume(..),
                    )) => {}
                    Poll::Ready(request) => return Poll::Ready(Some(request)),
                    Poll::Pending => break,
                }
            }
            step.as_mut().poll(context).map(|()| None)
        })
        .await
    }
}

impl Follower<'_> {
    pub(super) async fn refresh_playback(
        &mut self,
        connection: &mut Connection,
        stale: &mut SubscriptionMask,
    ) -> Result<Vec<PlaybackStream>, Ended> {
        let listed = connection.call(&Command::GetSinkInputInfoList, stale, |body| {
            wire::playback_streams(body)
        });
        let playback = self.requests.watched(listed).await?;
        if self.playback_told.as_ref() != Some(&playback) {
            self.playback_told = Some(playback.clone());
            self.tell(AudioFact::Playback(playback.clone())).await;
        }
        Ok(playback)
    }

    pub(super) async fn route_requested(
        &mut self,
        connection: &mut Connection,
        sink: Option<SinkFact>,
        sink_name: Option<&[u8]>,
        playback: &[PlaybackStream],
        default_sink: &mut Option<Vec<u8>>,
        stale: &mut SubscriptionMask,
    ) -> Result<(), Ended> {
        let Some(streams) = self.requests.route.take() else {
            return Ok(());
        };
        let (Some(target_sink), Some(name)) = (sink, sink_name) else {
            return Ok(());
        };
        let to_move: Vec<u32> = streams
            .into_iter()
            .filter(|&id| {
                !playback
                    .iter()
                    .any(|stream| stream.index == id && stream.sink_index == target_sink.index)
            })
            .collect();
        self.route_playback(connection, target_sink, name, &to_move, default_sink, stale)
            .await
    }

    async fn route_playback(
        &mut self,
        connection: &mut Connection,
        sink: SinkFact,
        sink_name: &[u8],
        streams: &[u32],
        default_sink: &mut Option<Vec<u8>>,
        stale: &mut SubscriptionMask,
    ) -> Result<(), Ended> {
        if !sink.is_default {
            let name = CString::new(sink_name).map_err(|error| Lost::Io(error.into()))?;
            let command = Command::SetDefaultSink(name);
            let set = connection.call(&command, stale, |_| Ok(()));
            match self.requests.watched(set).await {
                Ok(()) => {
                    *default_sink = Some(sink_name.to_vec());
                    *stale |= SubscriptionMask::SERVER;
                }
                Err(Ended::Lost(lost @ Lost::Refused { .. })) => {
                    log(&format!("audio: could not set default sink: {lost}"));
                }
                Err(ended) => return Err(ended),
            }
        }
        for &stream_index in streams {
            let command = Command::MoveSinkInput(MoveSinkInputParams {
                stream_index,
                sink_index: sink.index,
            });
            let moved = connection.call(&command, stale, |_| Ok(()));
            match self.requests.watched(moved).await {
                Ok(()) => *stale |= SubscriptionMask::SINK_INPUT,
                Err(Ended::Lost(Lost::Refused {
                    command: CommandTag::MoveSinkInput,
                    code: NO_ENTITY,
                })) => {}
                Err(Ended::Lost(lost @ Lost::Refused { .. })) => {
                    log(&format!(
                        "audio: could not move stream {stream_index}: {lost}"
                    ));
                }
                Err(ended) => return Err(ended),
            }
        }
        log("audio: routed playback to AirPods");
        Ok(())
    }
}
