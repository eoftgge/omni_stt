#[cfg(test)]
mod tests;

use super::ffi::{FnResult, VoskApi, VoskModel, VoskRecognizer};
use std::ffi::{CStr, CString};
use std::path::Path;
use std::sync::Arc;

pub struct Model {
    api: Arc<VoskApi>,
    ptr: *mut VoskModel,
}

unsafe impl Send for Model {}
unsafe impl Sync for Model {}

impl Model {
    pub fn load(api: Arc<VoskApi>, path: &Path) -> Result<Self, String> {
        // The usual place for models is inside the current folder. From there on
        // the path is plain Latin, whatever the folders above it are called.
        let relative = std::env::current_dir()
            .ok()
            .and_then(|dir| path.strip_prefix(dir).ok())
            .unwrap_or(path);
        let c_path = encode(relative).ok_or_else(|| {
            format!(
                "Vosk cannot open {}, move the model to a folder with a plain Latin name",
                path.display()
            )
        })?;

        let ptr = unsafe { (api.model_new)(c_path.as_ptr()) };
        if ptr.is_null() {
            return Err(format!("failed to load model from {}", path.display()));
        }
        Ok(Self { api, ptr })
    }
}

impl Drop for Model {
    fn drop(&mut self) {
        unsafe { (self.api.model_free)(self.ptr) };
    }
}

/// Vosk opens files through the C runtime, which on Windows takes paths in the
/// system's code page rather than in UTF-8. `None` if it has no such letters.
#[cfg(windows)]
fn encode(path: &Path) -> Option<CString> {
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Globalization::{
        CP_ACP, CP_UTF8, GetACP, WC_NO_BEST_FIT_CHARS, WideCharToMultiByte,
    };

    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    let len = i32::try_from(wide.len()).ok()?;
    // At most two bytes a letter in the old code pages, four in UTF-8.
    let mut bytes = vec![0; wide.len() * 4];
    let mut has_lost = 0;
    // UTF-8 is the code page on some systems, and it refuses both of these.
    let is_utf8 = unsafe { GetACP() } == CP_UTF8;
    let (flags, lost) = if is_utf8 {
        (0, null_mut())
    } else {
        (WC_NO_BEST_FIT_CHARS, &raw mut has_lost)
    };
    let written = unsafe {
        WideCharToMultiByte(
            CP_ACP,
            flags,
            wide.as_ptr(),
            len,
            bytes.as_mut_ptr(),
            bytes.len() as i32,
            null(),
            lost,
        )
    };
    if written <= 0 || has_lost != 0 {
        return None;
    }
    bytes.truncate(written as usize);
    CString::new(bytes).ok()
}

#[cfg(not(windows))]
fn encode(path: &Path) -> Option<CString> {
    use std::os::unix::ffi::OsStrExt;

    CString::new(path.as_os_str().as_bytes()).ok()
}

pub enum Decoding {
    Final,
    Partial,
    Failed,
}

pub struct Recognizer {
    api: Arc<VoskApi>,
    /// keeps the model alive: can’t release it before the recognizer.
    _model: Arc<Model>,
    ptr: *mut VoskRecognizer,
}

unsafe impl Send for Recognizer {}

impl Recognizer {
    pub fn new(model: Arc<Model>, sample_rate: f32) -> Result<Self, String> {
        let api = Arc::clone(&model.api);
        let ptr = unsafe { (api.recognizer_new)(model.ptr, sample_rate) };
        if ptr.is_null() {
            // todo: вменяемая ошибка
            return Err("failed to create recognizer".to_owned());
        }
        Ok(Self {
            api,
            _model: model,
            ptr,
        })
    }

    pub fn accept(&mut self, samples: &[i16]) -> Decoding {
        let len = samples.len().min(i32::MAX as usize) as i32;
        match unsafe { (self.api.accept_waveform_s)(self.ptr, samples.as_ptr(), len) } {
            1 => Decoding::Final,
            0 => Decoding::Partial,
            _ => Decoding::Failed,
        }
    }

    pub fn result(&mut self) -> String {
        self.take(self.api.result)
    }

    pub fn partial_result(&mut self) -> String {
        self.take(self.api.partial_result)
    }

    pub fn final_result(&mut self) -> String {
        self.take(self.api.final_result)
    }

    fn take(&self, f: FnResult) -> String {
        let raw = unsafe { f(self.ptr) };
        if raw.is_null() {
            return String::new();
        }
        unsafe { CStr::from_ptr(raw) }
            .to_string_lossy()
            .into_owned()
    }
}

impl Drop for Recognizer {
    fn drop(&mut self) {
        unsafe { (self.api.recognizer_free)(self.ptr) };
    }
}
