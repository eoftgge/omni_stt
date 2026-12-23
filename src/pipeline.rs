use crate::audio;
use crate::audio::captures::{Captures, Devices};
use crate::audio::device::{AudioSource, AvailableDevice, MappableAvailableDevices};
use crate::audio::mixer::{AudioMixer, MixerInput};
use crate::audio::resample::AudioConverter;
use crate::audio::{AudioSample, AudioSession};
use crate::errors::OmniSttErrors;
use crate::event::{PipelineEvent, StopReason};
use crate::settings::SettingsApp;
use crate::stt::factory::create_stt_backend;
use crate::stt::worker::GenericSttWorker;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use tokio::sync::mpsc::{Receiver, Sender, channel};
use tokio_util::sync::{CancellationToken, DropGuard};

const POOL_CAPACITY: usize = 2048;

/// A running capture-to-subtitles pipeline. Read events from it, drop it to
/// stop everything.
pub struct Pipeline {
    pub receiver: Receiver<PipelineEvent>,

    /// Stops the captures alone; see `finish`.
    captures: CancellationToken,

    /// Cancels the captures, the worker and the event proxy. They select on
    /// this token, so there is nothing left to abort by hand. The mixer watches
    /// no token: it ends on its next tick, once the captures feeding it are
    /// gone. The worker's future dies mid-await, which closes the provider
    /// socket abruptly rather than with a close frame — deliberate; the server
    /// sees the dropped connection immediately either way.
    _shutdown: DropGuard,
}

impl Pipeline {
    pub async fn start<F>(
        settings: &SettingsApp,
        devices: Vec<AvailableDevice>,
        on_new_event: F,
    ) -> Result<Self, OmniSttErrors>
    where
        F: Fn() + Send + Sync + 'static,
    {
        if devices.is_empty() {
            return Err(OmniSttErrors::NotFoundAudioDevice);
        }

        let cancel = CancellationToken::new();
        let worker_cancel = cancel.clone();
        let proxy_cancel = cancel.clone();
        let captures_cancel = cancel.child_token();
        let captures_stop = captures_cancel.clone();

        let (tx_worker, mut rx_worker) = channel::<PipelineEvent>(128);
        let (tx_event, rx_event) = channel::<PipelineEvent>(128);
        let (tx_recycle, rx_recycle) = channel::<AudioSample>(POOL_CAPACITY);
        let (tx_mixed, rx_mixed) = channel::<AudioSample>(POOL_CAPACITY);

        // Selected, but not connected right now. They join once they are.
        let missing: Vec<AudioSource> = settings
            .audio
            .sources
            .iter()
            .filter(|source| source.is_native())
            .filter(|source| !devices.iter().any(|device| device.source() == **source))
            .cloned()
            .collect();

        // Independent sources add in power, not amplitude: N of them land
        // around √N times one, not N times. Dividing by N would quietly rob
        // every source of level for a collision that mostly does not happen,
        // and the saturating add in the mixer is there for when it does.
        // Missing ones count too, so that the level, and with it the silence
        // threshold, does not depend on what is plugged in.
        let source_count = devices.len() + missing.len();
        let system = SystemDevices {
            target_peak: audio::FULL_SCALE_PEAK / (source_count as f32).sqrt(),
            tx_event: tx_worker.clone(),
        };

        let mut opened = Vec::with_capacity(devices.len());
        let mut inputs = Vec::with_capacity(devices.len());
        for device in devices {
            let source = device.source();
            let (session, input) = system.capture(device)?;
            opened.push((source, session, Arc::clone(&input.lost)));
            inputs.push(input);
        }

        let (tx_inputs, rx_inputs) = channel::<MixerInput>(source_count);
        tokio::spawn(AudioMixer::new(inputs, rx_inputs, rx_recycle, tx_mixed).run());

        let backend = create_stt_backend(&settings.provider).await?;
        let worker = GenericSttWorker::new(
            rx_mixed,
            tx_recycle,
            tx_worker.clone(),
            settings.audio.hangover_chunks,
            settings.audio.vad_threshold,
            backend,
        );

        let mut captures = Captures::new(system, tx_inputs);
        for (source, session, lost) in opened {
            session.play()?;
            captures.add_running(source, session, lost);
        }
        for source in missing {
            captures.add_missing(source);
        }

        tokio::spawn(async move {
            tokio::select! {
                _ = captures.run() => {}
                _ = captures_cancel.cancelled() => {}
            }
        });

        tokio::spawn(async move {
            tokio::select! {
                res = worker.run() => {
                    let reason = match res {
                        Ok(()) => StopReason::AudioEnded,
                        Err(e) => StopReason::Failed(e),
                    };
                    tracing::warn!("Pipeline stopped: {reason:?}");
                    let _ = tx_worker.send(PipelineEvent::Stopped(reason)).await;
                }
                _ = worker_cancel.cancelled() => {
                    tracing::info!("Worker cancelled gracefully via token");
                }
            }
        });
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    event = rx_worker.recv() => {
                        let Some(event) = event else {
                            break;
                        };
                        if tx_event.send(event).await.is_err() {
                            break;
                        }
                        on_new_event();
                    }
                    _ = proxy_cancel.cancelled() => {
                        tracing::info!("Proxy task cancelled gracefully");
                        break;
                    }
                }
            }
        });
        Ok(Self {
            receiver: rx_event,
            captures: captures_stop,
            _shutdown: cancel.drop_guard(),
        })
    }

    /// Stops listening, but lets the words already spoken come through.
    /// `Stopped` follows once they have.
    pub fn finish(&self) {
        self.captures.cancel();
    }

    /// A pipeline with nothing behind it but the given end of its events.
    #[cfg(test)]
    pub(crate) fn fake(receiver: Receiver<PipelineEvent>) -> Self {
        let cancel = CancellationToken::new();
        Self {
            receiver,
            captures: cancel.child_token(),
            _shutdown: cancel.drop_guard(),
        }
    }
}

/// The real devices, as `Captures` needs them.
struct SystemDevices {
    target_peak: f32,
    tx_event: Sender<PipelineEvent>,
}

impl SystemDevices {
    /// Opens a capture without starting it.
    fn capture(
        &self,
        device: AvailableDevice,
    ) -> Result<(AudioSession, MixerInput), OmniSttErrors> {
        let config = device.stream_config()?;

        tracing::info!(
            "Capturing {:?} '{}' at {} Hz, {} ch",
            device.kind(),
            device.name(),
            config.sample_rate,
            config.channels
        );
        let converter = AudioConverter::new(config.sample_rate, config.channels)
            .with_target_peak(self.target_peak);

        let (tx_capture, rx_capture) = channel::<AudioSample>(POOL_CAPACITY);
        let (tx_recycle, rx_recycle) = channel::<AudioSample>(POOL_CAPACITY);

        // The audio thread never allocates (see `AudioSession::open`), so
        // every buffer it will fill has to exist before the stream starts.
        for _ in 0..audio::POOL_BUFFERS {
            let _ = tx_recycle.try_send(Vec::with_capacity(audio::CHUNK_CAPACITY));
        }

        let lost = Arc::new(AtomicBool::new(false));
        let session = AudioSession::open(
            device.into_inner(),
            config,
            converter,
            tx_capture,
            rx_recycle,
            self.tx_event.clone(),
            Arc::clone(&lost),
        )?;
        let input = MixerInput {
            rx: rx_capture,
            tx_recycle,
            lost,
        };
        Ok((session, input))
    }
}

impl Devices for SystemDevices {
    type Session = AudioSession;

    fn open(&self, source: &AudioSource) -> Result<(AudioSession, MixerInput), OmniSttErrors> {
        let device = MappableAvailableDevices::from_default_host()
            .get(source.kind, &source.id)
            .cloned()
            .ok_or(OmniSttErrors::NotFoundAudioDevice)?;
        let (session, input) = self.capture(device)?;
        session.play()?;
        Ok((session, input))
    }

    /// Windows only. Elsewhere a lost device always reports an error, and ALSA
    /// may leave out a device for being busy with our own capture.
    fn present(&self, sources: &[AudioSource]) -> Option<Vec<bool>> {
        if !cfg!(windows) {
            return None;
        }
        let devices = MappableAvailableDevices::from_default_host();
        let present = sources
            .iter()
            .map(|source| devices.get(source.kind, &source.id).is_some())
            .collect();
        Some(present)
    }
}
