pub mod engine;
pub mod ffi;
pub mod setup;

#[cfg(test)]
mod tests;

use crate::event::{PipelineError, PipelineEvent, TranscriptData};
use crate::settings::provider::VoxtralSettings;
use crate::stt::adapters::voxtral::engine::{Engine, Recognizer};
use crate::stt::adapters::voxtral::ffi::EngineApi;
use crate::stt::backend::{SttBackend, SttSession};
use async_trait::async_trait;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use tokio::sync::mpsc::{Receiver, Sender, channel};

const QUEUE: usize = 100;

/// Three seconds of audio waiting means the computer cannot keep up, and the
/// subtitles would only fall further behind. Skip to the last second instead.
const MAX_BACKLOG: usize = 15;
const KEPT_BACKLOG: usize = 5;

const TOO_SLOW: &str = "This computer is too slow for Voxtral, some speech is skipped";

enum Command {
    Audio(Vec<i16>),
    Settle,
    Finish,
}

/// One model at a time: two of them may not fit into the video memory.
static LOADING: Mutex<()> = Mutex::new(());

pub(super) const CANCELLED: &str = "Loading was cancelled";

/// The engine cannot be interrupted while it reads the model file, so a
/// cancelled load goes on in the background. The next one waits for it here,
/// and what nobody needs any more is freed before that one begins.
fn load_exclusively<T>(
    cancelled: &AtomicBool,
    load: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let _loading = LOADING.lock().unwrap_or_else(PoisonError::into_inner);
    if cancelled.load(Ordering::Relaxed) {
        return Err(CANCELLED.to_owned());
    }
    let loaded = load()?;
    if cancelled.load(Ordering::Relaxed) {
        return Err(CANCELLED.to_owned());
    }
    Ok(loaded)
}

/// Tells the loading thread that the future waiting for it is gone.
struct CancelOnDrop(Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

type Events = Sender<Result<PipelineEvent, PipelineError>>;

/// Puts a space between streams: each one starts as if nothing had been said
/// before it.
#[derive(Default)]
struct Joiner {
    spoken: bool,
    in_stream: bool,
}

impl Joiner {
    fn join(&mut self, text: &str) -> Option<String> {
        let text = if self.in_stream {
            text
        } else {
            text.trim_start()
        };
        if text.is_empty() {
            return None;
        }
        let separator = if self.spoken && !self.in_stream {
            " "
        } else {
            ""
        };
        self.spoken = true;
        self.in_stream = true;
        Some(format!("{separator}{text}"))
    }

    fn end_stream(&mut self) {
        self.in_stream = false;
    }
}

fn run_recognition_loop(
    recognizer: &mut dyn Recognizer,
    mut commands: Receiver<Command>,
    events: &Events,
    cancelled: &AtomicBool,
) {
    // The session before this one may have been dropped in mid-sentence.
    recognizer.reset();
    let mut joiner = Joiner::default();
    let mut warned = false;

    while let Some(command) = commands.blocking_recv() {
        if cancelled.load(Ordering::Relaxed) {
            return;
        }

        let too_slow = commands.len() > MAX_BACKLOG;
        let finish = matches!(command, Command::Finish);
        let (result, stream_ended) = match command {
            Command::Audio(samples) if !too_slow => (recognizer.accept(&samples), false),
            _ => (recognizer.settle(), true),
        };
        let text = match result {
            Ok(text) => text,
            Err(e) => {
                let _ = events.blocking_send(Err(PipelineError::RecoverableAPIError(e)));
                return;
            }
        };

        if let Some(text) = joiner.join(&text) {
            let event = PipelineEvent::Transcript(TranscriptData {
                text,
                speaker: None,
            });
            if events.blocking_send(Ok(event)).is_err() {
                return;
            }
        }
        if stream_ended {
            joiner.end_stream();
        }
        if finish {
            let _ = events.blocking_send(Ok(PipelineEvent::Disconnected));
            return;
        }
        if too_slow {
            // `Finish` is always the last command, so this never skips it.
            while commands.len() > KEPT_BACKLOG && commands.try_recv().is_ok() {}
            tracing::warn!("Voxtral is behind the audio, skipping to the latest");
            if !warned {
                warned = true;
                let _ = events.blocking_send(Ok(PipelineEvent::Warning(TOO_SLOW.to_owned())));
            }
        }
    }
}

pub struct VoxtralBackend {
    /// The model runs one stream at a time, so a session waits for the one
    /// before it to let go.
    recognizer: Arc<Mutex<dyn Recognizer>>,
}

impl VoxtralBackend {
    pub async fn new(settings: &VoxtralSettings) -> Result<Self, PipelineError> {
        let settings = settings.clone();
        let cancelled = Arc::new(AtomicBool::new(false));
        let _cancel = CancelOnDrop(Arc::clone(&cancelled));
        let engine = tokio::task::spawn_blocking(move || {
            load_exclusively(&cancelled, || {
                let library = &settings.library_path;
                let api = EngineApi::load((!library.as_os_str().is_empty()).then_some(library))?;
                let delay = settings.delay.tokens();
                Engine::load(api, &settings.model_path, delay, &cancelled)
            })
        })
        .await
        .map_err(|_| PipelineError::FatalAPIError("Voxtral load task panicked".into()))?
        .map_err(PipelineError::FatalAPIError)?;

        Ok(Self {
            recognizer: Arc::new(Mutex::new(engine)),
        })
    }
}

#[async_trait]
impl SttBackend for VoxtralBackend {
    async fn connect(&self) -> Result<Box<dyn SttSession>, PipelineError> {
        let recognizer = Arc::clone(&self.recognizer);
        let (commands, commands_rx) = channel(QUEUE);
        let (events_tx, events) = channel(QUEUE);
        let cancelled = Arc::new(AtomicBool::new(false));
        let loop_cancelled = Arc::clone(&cancelled);

        tokio::task::spawn_blocking(move || {
            let mut recognizer = recognizer.lock().unwrap_or_else(PoisonError::into_inner);
            run_recognition_loop(&mut *recognizer, commands_rx, &events_tx, &loop_cancelled);
        });
        Ok(Box::new(VoxtralSession {
            commands,
            events,
            cancelled,
        }))
    }
}

pub struct VoxtralSession {
    commands: Sender<Command>,
    events: Receiver<Result<PipelineEvent, PipelineError>>,
    cancelled: Arc<AtomicBool>,
}

impl VoxtralSession {
    async fn command(&self, command: Command) -> Result<(), PipelineError> {
        self.commands
            .send(command)
            .await
            .map_err(|_| PipelineError::ConnectionLost)
    }
}

impl Drop for VoxtralSession {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

#[async_trait]
impl SttSession for VoxtralSession {
    async fn send(&mut self, audio: &[u8]) -> Result<(), PipelineError> {
        let samples: &[i16] = bytemuck::cast_slice(audio);
        self.command(Command::Audio(samples.to_vec())).await
    }

    async fn recv_event(&mut self) -> Result<PipelineEvent, PipelineError> {
        self.events
            .recv()
            .await
            .unwrap_or(Err(PipelineError::ConnectionLost))
    }

    async fn finalize(&mut self) -> Result<(), PipelineError> {
        self.command(Command::Settle).await
    }

    async fn finish(&mut self) -> Result<bool, PipelineError> {
        self.command(Command::Finish).await?;
        Ok(true)
    }
}
