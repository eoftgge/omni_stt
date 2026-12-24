use crate::audio::resample::AudioConverter;
use crate::audio::{AudioSample, CHUNK_CAPACITY, CHUNK_SAMPLES};
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::mpsc::{Receiver, Sender};

/// Turns whatever a capture hears into chunks for the mixer. Never allocates
/// or waits, so an audio thread may call it.
pub struct Feeder {
    converter: AudioConverter,
    tx_audio: Sender<AudioSample>,
    rx_recycle: Receiver<AudioSample>,
    accumulator: AudioSample,
    /// A chunk the channel refused, kept for reuse: freeing it would cost the
    /// audio thread as much as allocating.
    spare: Option<AudioSample>,
}

impl Feeder {
    pub fn new(
        converter: AudioConverter,
        tx_audio: Sender<AudioSample>,
        rx_recycle: Receiver<AudioSample>,
    ) -> Self {
        Self {
            converter,
            tx_audio,
            rx_recycle,
            accumulator: Vec::with_capacity(CHUNK_CAPACITY),
            spare: None,
        }
    }

    pub fn feed(&mut self, data: &[f32]) {
        // Fed in bounded blocks, so neither the converter's scratch
        // buffer nor the accumulator outgrows what was allocated up
        // front, however much the backend hands over at once.
        for block in data.chunks(self.converter.max_block_len()) {
            self.converter.push(block, &mut self.accumulator);
            if self.accumulator.len() < CHUNK_SAMPLES {
                continue;
            }

            // A dry pool means all POOL_BUFFERS are waiting downstream:
            // the mixer has not drained for over a second, and its own
            // MAX_PENDING cap would drop this audio anyway.
            let Some(mut next) = self
                .spare
                .take()
                .or_else(|| self.rx_recycle.try_recv().ok())
            else {
                self.accumulator.clear();
                continue;
            };
            next.clear();
            std::mem::swap(&mut self.accumulator, &mut next);

            match self.tx_audio.try_send(next) {
                Ok(()) => {}
                Err(TrySendError::Full(chunk)) => {
                    tracing::debug!("Audio buffer is full");
                    self.spare = Some(chunk);
                }
                Err(TrySendError::Closed(chunk)) => {
                    tracing::debug!("Capture channel closed");
                    self.spare = Some(chunk);
                }
            }
        }
    }
}
