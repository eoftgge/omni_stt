pub mod captures;
pub mod device;
pub mod mixer;
pub mod resample;
pub mod utils;

use crate::errors::OmniSttErrors;
use crate::event::PipelineEvent;
use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::{Device, Error, ErrorKind, Stream, StreamConfig};
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::mpsc::{Receiver, Sender};

use crate::audio::resample::AudioConverter;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Samples per chunk handed downstream.
pub const CHUNK_SAMPLES: usize = 3200;

/// How long one chunk lasts at the 16 kHz target rate. The mixer ticks on it,
/// so the two stay in step by construction rather than by a matching pair of
/// magic numbers.
pub const CHUNK_PERIOD: Duration = Duration::from_millis(CHUNK_SAMPLES as u64 * 1000 / 16_000);

/// Capacity of a chunk buffer. A chunk is handed on once it has reached
/// `CHUNK_SAMPLES`, and the capture callback feeds the converter in blocks of
/// at most 100 ms (`AudioConverter::max_block_len`), so one push overshoots by
/// under 1602 samples and never reallocates.
pub const CHUNK_CAPACITY: usize = CHUNK_SAMPLES * 2;

/// Buffers seeded into each capture's pool before its stream starts. A chunk
/// leaves every 200 ms and the mixer returns it on its next tick, so two or
/// three are in flight; the rest cover a mixer stalled for about a second.
pub const POOL_BUFFERS: usize = 8;

/// What a lone capture aims for. With several, each takes a share of it.
pub const FULL_SCALE_PEAK: f32 = 0.9;

pub type AudioSample = Vec<i16>;

pub struct AudioSession {
    stream: Stream,
}

impl AudioSession {
    pub fn new(stream: Stream) -> Self {
        Self { stream }
    }

    pub fn open(
        device: Device,
        config: StreamConfig,
        mut converter: AudioConverter,
        tx_audio: Sender<AudioSample>,
        mut rx_recycle: Receiver<AudioSample>,
        tx_event: Sender<PipelineEvent>,
        lost: Arc<AtomicBool>,
    ) -> Result<Self, OmniSttErrors> {
        let block_len = converter.max_block_len();
        let mut accumulator = Vec::with_capacity(CHUNK_CAPACITY);
        // A chunk the channel refused, kept for reuse: freeing it here would
        // cost the audio thread as much as allocating.
        let mut spare: Option<AudioSample> = None;

        let stream = device.build_input_stream(
            config,
            move |data: &[f32], _: &cpal::InputCallbackInfo| {
                // Fed in bounded blocks, so neither the converter's scratch
                // buffer nor the accumulator outgrows what was allocated up
                // front, however much the backend hands over at once.
                for block in data.chunks(block_len) {
                    converter.push(block, &mut accumulator);
                    if accumulator.len() < CHUNK_SAMPLES {
                        continue;
                    }

                    // A dry pool means all POOL_BUFFERS are waiting downstream:
                    // the mixer has not drained for over a second, and its own
                    // MAX_PENDING cap would drop this audio anyway.
                    let Some(mut next) = spare.take().or_else(|| rx_recycle.try_recv().ok()) else {
                        accumulator.clear();
                        continue;
                    };
                    next.clear();
                    std::mem::swap(&mut accumulator, &mut next);

                    match tx_audio.try_send(next) {
                        Ok(()) => {}
                        Err(TrySendError::Full(chunk)) => {
                            tracing::debug!("Audio buffer is full");
                            spare = Some(chunk);
                        }
                        Err(TrySendError::Closed(chunk)) => {
                            tracing::debug!("Capture channel closed");
                            spare = Some(chunk);
                        }
                    }
                }
            },
            audio_error_callback(tx_event, lost),
            None,
        )?;

        Ok(Self::new(stream))
    }

    pub fn play(&self) -> Result<(), Error> {
        self.stream.play()
    }
}

/// cpal calls this from the audio thread and never restarts the stream
/// afterwards, so a single error ends the capture. The latch keeps a backend
/// that reports repeatedly from stacking toasts on the user.
///
/// `lost` tells the mixer, which cannot rely on the channel closing: when the
/// default device changes, WASAPI reports it and goes on capturing the old one,
/// by then usually silent.
fn audio_error_callback(
    tx_event: Sender<PipelineEvent>,
    lost: Arc<AtomicBool>,
) -> impl FnMut(Error) + Send + 'static {
    let mut reported = false;

    move |err| {
        // Must return before the latch: a hiccup that armed it would silence
        // a real device loss later in the same session.
        if is_transient(&err) {
            tracing::warn!("Audio glitch, continuing: {}", err);
            return;
        }

        tracing::error!("Audio capture stopped: {}", err);
        if reported {
            return;
        }
        reported = true;
        lost.store(true, Ordering::Relaxed);

        let text = match err.kind() {
            ErrorKind::DeviceNotAvailable => "Audio device disconnected".to_string(),
            ErrorKind::StreamInvalidated => "Audio device changed".to_string(),
            _ => format!("Audio capture failed: {err}"),
        };

        let _ = tx_event.try_send(PipelineEvent::AudioLost(text));
    }
}

/// Errors after which the backend keeps delivering audio: a dropped or doubled
/// buffer, a stream that has already followed the new default device (macOS), a
/// refused thread priority. Listed explicitly, so anything we have not seen
/// before is still treated as fatal.
fn is_transient(err: &Error) -> bool {
    matches!(
        err.kind(),
        ErrorKind::Xrun | ErrorKind::DeviceChanged | ErrorKind::RealtimeDenied
    )
}
