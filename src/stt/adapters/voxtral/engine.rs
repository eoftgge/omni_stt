#[cfg(test)]
mod tests;

use super::CANCELLED;
use super::ffi::{EngineApi, EngineModel, EngineSession, StreamParams, StreamText, borrowed};
use super::ffi::{Ext, VoxtralStreamExt};
use std::ffi::{CString, c_int};
use std::mem::MaybeUninit;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};

const MODEL_ARCH: &str = "voxtral_realtime";
const SAMPLE_RATE: usize = 16_000;

/// One stream holds just under three hours, after which the engine silently
/// stops adding text. Without a single pause in speech until then, start anew.
const MAX_STREAM_SAMPLES: usize = SAMPLE_RATE * 60 * 60 * 2;

/// The first run on a GPU compiles its shaders, which can take seconds. Better
/// while the model loads than in the middle of the first sentence.
const WARM_UP_SAMPLES: usize = SAMPLE_RATE * 2;

/// What the recognition loop needs from the engine, so that tests can do
/// without a GPU and a model of several gigabytes.
pub trait Recognizer: Send {
    /// Text that `samples` have added.
    fn accept(&mut self, samples: &[i16]) -> Result<String, String>;
    /// The speech is over: whatever is still missing from its text. The next
    /// `accept` starts a new stream.
    fn settle(&mut self) -> Result<String, String>;
    /// Drops a stream left unfinished.
    fn reset(&mut self);
}

struct Model {
    api: &'static EngineApi,
    ptr: *mut EngineModel,
}

impl Drop for Model {
    fn drop(&mut self) {
        unsafe { (self.api.model_free)(self.ptr) };
    }
}

pub struct Engine {
    ptr: *mut EngineSession,
    delay_tokens: i32,
    active: bool,
    fed: usize,
    cursor: TextCursor,
    pcm: Vec<f32>,
    /// Freed after the session, which `Drop` does first.
    model: Model,
}

// The engine allows a session to move between threads as long as only one uses
// it at a time, and every method that touches it takes `&mut self`.
unsafe impl Send for Engine {}

impl Engine {
    pub fn load(
        api: &'static EngineApi,
        path: &Path,
        delay_tokens: i32,
        cancelled: &AtomicBool,
    ) -> Result<Self, String> {
        let c_path = path
            .to_str()
            .and_then(|path| CString::new(path).ok())
            .ok_or("the model path cannot be passed to the engine")?;

        api.check(
            unsafe { (api.init_backends_default)() },
            "no device to run on",
        )?;

        let mut ptr = null_mut();
        api.check(
            unsafe { (api.model_load_file)(c_path.as_ptr(), null(), &mut ptr) },
            &format!("failed to load {}", path.display()),
        )?;
        let model = Model { api, ptr };

        let arch = unsafe { borrowed((api.model_arch)(ptr)) };
        if arch != MODEL_ARCH {
            return Err(format!(
                "{} is a {arch} model, not Voxtral Realtime",
                path.display()
            ));
        }
        tracing::info!("Voxtral runs on {}", unsafe {
            borrowed((api.model_backend)(ptr))
        });

        let mut session = null_mut();
        api.check(
            unsafe { (api.session_init)(ptr, null(), &mut session) },
            "failed to prepare the model",
        )?;

        let mut engine = Self {
            ptr: session,
            delay_tokens,
            active: false,
            fed: 0,
            cursor: TextCursor::default(),
            pcm: Vec::new(),
            model,
        };
        engine.warm_up(cancelled)?;
        Ok(engine)
    }

    fn warm_up(&mut self, cancelled: &AtomicBool) -> Result<(), String> {
        for chunk in vec![0; WARM_UP_SAMPLES].chunks(crate::audio::CHUNK_SAMPLES) {
            if cancelled.load(Ordering::Relaxed) {
                return Err(CANCELLED.to_owned());
            }
            self.accept(chunk)?;
        }
        self.settle().map(|_| ())
    }

    fn begin(&mut self) -> Result<(), String> {
        let api = self.model.api;
        let mut ext = VoxtralStreamExt::default();
        let mut params = MaybeUninit::<StreamParams>::zeroed();
        let status = unsafe {
            (api.voxtral_ext_init)(&mut ext);
            ext.num_delay_tokens = self.delay_tokens;
            // Decode on every chunk: they are 200 ms apart as it is.
            ext.min_decode_interval_ms = 0;

            (api.stream_params_init)(params.as_mut_ptr());
            let mut params = params.assume_init();
            params.family = (&raw const ext).cast::<Ext>();
            (api.stream_begin)(self.ptr, null(), &params)
        };
        api.check(status, "failed to start a stream")?;

        self.active = true;
        self.fed = 0;
        self.cursor = TextCursor::default();
        Ok(())
    }

    fn new_text(&mut self) -> Result<String, String> {
        let api = self.model.api;
        let mut text = MaybeUninit::<StreamText>::zeroed();
        let (status, text) = unsafe {
            (api.stream_text_init)(text.as_mut_ptr());
            let status = (api.stream_get_text)(self.ptr, text.as_mut_ptr());
            (status, text.assume_init())
        };
        api.check(status, "failed to read the text")?;
        if text.committed_text.is_null() {
            return Ok(String::new());
        }

        let committed = unsafe {
            std::slice::from_raw_parts(
                text.committed_text.cast::<u8>(),
                text.committed_text_bytes as usize,
            )
        };
        Ok(self.cursor.advance(committed))
    }
}

impl Recognizer for Engine {
    fn accept(&mut self, samples: &[i16]) -> Result<String, String> {
        if samples.is_empty() {
            return Ok(String::new());
        }
        let mut text = String::new();
        if self.active && self.fed >= MAX_STREAM_SAMPLES {
            text = self.settle()?;
        }
        if !self.active {
            self.begin()?;
        }

        self.pcm.clear();
        self.pcm
            .extend(samples.iter().map(|&s| f32::from(s) / 32768.0));
        let status = unsafe {
            (self.model.api.stream_feed)(
                self.ptr,
                self.pcm.as_ptr(),
                self.pcm.len() as c_int,
                null_mut(),
            )
        };
        self.model.api.check(status, "recognition failed")?;
        self.fed += samples.len();
        text.push_str(&self.new_text()?);
        Ok(text)
    }

    fn settle(&mut self) -> Result<String, String> {
        if !self.active {
            return Ok(String::new());
        }
        self.active = false;
        let status = unsafe { (self.model.api.stream_finalize)(self.ptr, null_mut()) };
        self.model.api.check(status, "recognition failed")?;
        self.new_text()
    }

    fn reset(&mut self) {
        self.active = false;
        unsafe { (self.model.api.stream_reset)(self.ptr) };
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        unsafe { (self.model.api.session_free)(self.ptr) };
    }
}

/// How much of a stream's text has been passed on. The engine only ever adds to
/// it, but returns all of it every time.
#[derive(Default)]
struct TextCursor {
    taken: usize,
}

impl TextCursor {
    /// A token can end in the middle of a character. Its bytes then wait for
    /// the rest of it.
    fn advance(&mut self, committed: &[u8]) -> String {
        let Some(new) = committed.get(self.taken..) else {
            return String::new();
        };
        let mut text = String::with_capacity(new.len());
        let mut rest = new;
        loop {
            match std::str::from_utf8(rest) {
                Ok(valid) => {
                    text.push_str(valid);
                    rest = &[];
                }
                Err(e) => {
                    let (valid, broken) = rest.split_at(e.valid_up_to());
                    text.push_str(std::str::from_utf8(valid).unwrap_or_default());
                    rest = broken;
                    if let Some(len) = e.error_len() {
                        text.push(char::REPLACEMENT_CHARACTER);
                        rest = &rest[len..];
                        continue;
                    }
                }
            }
            break;
        }
        self.taken += new.len() - rest.len();
        text
    }
}
