#[cfg(test)]
mod tests;

use crate::audio::device::AudioSource;
use crate::audio::mixer::MixerInput;
use crate::errors::OmniSttErrors;
use crate::stt::worker::backoff;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::mpsc::Sender;
use tokio::time::{Instant, MissedTickBehavior};

/// Audio that worked this long was healthy, so the next loss is a new one and
/// waits from the shortest delay again.
pub(crate) const STABLE_RUN: Duration = Duration::from_secs(30);

const CHECK_PERIOD: Duration = Duration::from_millis(500);

/// How often the running captures are looked up in the system's device list.
const PRESENCE_PERIOD: Duration = Duration::from_secs(5);

/// Opens and lists devices. Everything here may block.
pub trait Devices: Send + Sync + 'static {
    /// Dropping it stops the capture.
    type Session: Send + 'static;

    /// Starts capturing at once.
    fn open(&self, source: &AudioSource) -> Result<(Self::Session, MixerInput), OmniSttErrors>;

    /// Which of `sources` the system still has, or `None` when it cannot tell.
    fn present(&self, sources: &[AudioSource]) -> Option<Vec<bool>>;
}

/// Owns the running captures and brings back the ones that get lost, while the
/// rest and the connection to the provider carry on.
///
/// Once every capture is lost the mixer ends and the whole pipeline is started
/// again instead; see `Overlay::WaitingForAudio`.
pub struct Captures<D: Devices> {
    devices: Arc<D>,
    slots: Vec<Slot<D::Session>>,
    tx_inputs: Sender<MixerInput>,
}

struct Slot<S> {
    source: AudioSource,
    /// Attempts to open it since it last worked for `STABLE_RUN`.
    attempts: u32,
    state: SlotState<S>,
}

enum SlotState<S> {
    Running {
        _session: S,
        lost: Arc<AtomicBool>,
        since: Instant,
        /// Checks in a row that did not find the device.
        misses: u32,
    },
    Waiting {
        retry_at: Instant,
    },
}

impl<S> Slot<S> {
    fn run(&mut self, session: S, lost: Arc<AtomicBool>) {
        self.state = SlotState::Running {
            _session: session,
            lost,
            since: Instant::now(),
            misses: 0,
        };
    }

    fn wait(&mut self) {
        self.attempts = self.attempts.saturating_add(1);
        self.state = SlotState::Waiting {
            retry_at: Instant::now() + backoff(self.attempts),
        };
    }
}

impl<D: Devices> Captures<D> {
    pub fn new(devices: D, tx_inputs: Sender<MixerInput>) -> Self {
        Self {
            devices: Arc::new(devices),
            slots: Vec::new(),
            tx_inputs,
        }
    }

    /// Takes over a capture that is already running.
    pub fn add_running(&mut self, source: AudioSource, session: D::Session, lost: Arc<AtomicBool>) {
        let mut slot = Slot {
            source,
            attempts: 0,
            state: SlotState::Waiting {
                retry_at: Instant::now(),
            },
        };
        slot.run(session, lost);
        self.slots.push(slot);
    }

    /// A selected source whose device was not there at the start.
    pub fn add_missing(&mut self, source: AudioSource) {
        let mut slot = Slot {
            source,
            attempts: 0,
            state: SlotState::Waiting {
                retry_at: Instant::now(),
            },
        };
        slot.wait();
        self.slots.push(slot);
    }

    /// Never ends by itself; dropping it stops every capture.
    pub async fn run(mut self) {
        let mut check = tokio::time::interval(CHECK_PERIOD);
        check.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut next_presence = Instant::now() + PRESENCE_PERIOD;

        loop {
            check.tick().await;

            if Instant::now() >= next_presence {
                self.check_presence().await;
                next_presence = Instant::now() + PRESENCE_PERIOD;
            }
            for slot in &mut self.slots {
                release_if_lost(slot);
            }
            self.reopen_due().await;
        }
    }

    /// A loopback that was silent when its device went away may never report
    /// it: cpal waits for the next packet without a timeout. So look for the
    /// device itself, and only believe the second miss, as the list can be
    /// incomplete while devices come and go.
    async fn check_presence(&mut self) {
        let sources: Vec<_> = self.slots.iter().map(|slot| slot.source.clone()).collect();
        let devices = Arc::clone(&self.devices);
        let present = tokio::task::spawn_blocking(move || devices.present(&sources)).await;
        let Ok(Some(present)) = present else {
            return;
        };

        for (slot, present) in self.slots.iter_mut().zip(present) {
            let SlotState::Running { lost, misses, .. } = &mut slot.state else {
                continue;
            };
            *misses = if present { 0 } else { *misses + 1 };
            if *misses >= 2 && !lost.swap(true, Ordering::Relaxed) {
                tracing::warn!("{:?} device is gone without an error", slot.source.kind);
            }
        }
    }

    async fn reopen_due(&mut self) {
        for slot in &mut self.slots {
            if !matches!(slot.state, SlotState::Waiting { retry_at } if retry_at <= Instant::now())
            {
                continue;
            }

            let devices = Arc::clone(&self.devices);
            let source = slot.source.clone();
            let opened = tokio::task::spawn_blocking(move || devices.open(&source))
                .await
                .unwrap_or_else(|e| Err(OmniSttErrors::Internal(e.to_string())));

            match opened {
                Ok((session, input)) => {
                    let lost = Arc::clone(&input.lost);
                    if self.tx_inputs.send(input).await.is_err() {
                        // The mixer has ended, and the pipeline with it.
                        return;
                    }
                    tracing::info!("{:?} source is running again", slot.source.kind);
                    slot.run(session, lost);
                }
                Err(e) => {
                    tracing::debug!("{:?} source is still unavailable: {e}", slot.source.kind);
                    slot.wait();
                }
            }
        }
    }
}

/// Stops a lost capture right away: WASAPI goes on recording the old device
/// after an error, and the new capture must not be mixed with it.
fn release_if_lost<S>(slot: &mut Slot<S>) {
    let SlotState::Running { lost, since, .. } = &slot.state else {
        return;
    };
    if !lost.load(Ordering::Relaxed) {
        return;
    }
    if since.elapsed() >= STABLE_RUN {
        slot.attempts = 0;
    }
    slot.wait();
}
