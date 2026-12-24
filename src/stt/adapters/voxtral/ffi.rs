//! Source: https://github.com/handy-computer/transcribe.cpp/blob/v0.6.0/include/transcribe.h

#[cfg(test)]
mod tests;

use libloading::{Library, Symbol};
use std::ffi::{CStr, c_char, c_int, c_void};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

pub const STATUS_OK: c_int = 0;

const ABI_STREAM_PARAMS: c_int = 3;
const ABI_STREAM_TEXT: c_int = 10;
const ABI_EXT: c_int = 12;

const LOG_WARN: c_int = 2;
const LOG_ERROR: c_int = 3;

#[repr(C)]
pub struct EngineModel {
    _private: [u8; 0],
}

#[repr(C)]
pub struct EngineSession {
    _private: [u8; 0],
}

#[repr(C)]
#[derive(Default)]
pub struct Ext {
    pub size: u64,
    pub kind: u32,
}

#[repr(C)]
#[derive(Default)]
pub struct VoxtralStreamExt {
    pub ext: Ext,
    pub num_delay_tokens: i32,
    pub min_decode_interval_ms: i32,
}

#[repr(C)]
pub struct StreamParams {
    pub struct_size: u64,
    pub family: *const Ext,
    pub commit_policy: c_int,
    pub stable_prefix_agreement_n: u32,
}

#[repr(C)]
pub struct StreamText {
    pub struct_size: u64,
    pub full_text: *const c_char,
    pub full_text_bytes: u64,
    pub committed_text: *const c_char,
    pub committed_text_bytes: u64,
    pub tentative_text: *const c_char,
    pub tentative_text_bytes: u64,
    pub raw_tentative_start_bytes: u64,
}

type LogCallback = unsafe extern "C" fn(c_int, *const c_char, *mut c_void);

pub struct EngineApi {
    pub status_string: unsafe extern "C" fn(c_int) -> *const c_char,
    pub init_backends_default: unsafe extern "C" fn() -> c_int,
    pub model_load_file:
        unsafe extern "C" fn(*const c_char, *const c_void, *mut *mut EngineModel) -> c_int,
    pub model_free: unsafe extern "C" fn(*mut EngineModel),
    pub model_arch: unsafe extern "C" fn(*const EngineModel) -> *const c_char,
    pub model_backend: unsafe extern "C" fn(*const EngineModel) -> *const c_char,
    pub session_init:
        unsafe extern "C" fn(*mut EngineModel, *const c_void, *mut *mut EngineSession) -> c_int,
    pub session_free: unsafe extern "C" fn(*mut EngineSession),
    pub stream_params_init: unsafe extern "C" fn(*mut StreamParams),
    pub stream_text_init: unsafe extern "C" fn(*mut StreamText),
    pub voxtral_ext_init: unsafe extern "C" fn(*mut VoxtralStreamExt),
    pub stream_begin:
        unsafe extern "C" fn(*mut EngineSession, *const c_void, *const StreamParams) -> c_int,
    pub stream_feed:
        unsafe extern "C" fn(*mut EngineSession, *const f32, c_int, *mut c_void) -> c_int,
    pub stream_finalize: unsafe extern "C" fn(*mut EngineSession, *mut c_void) -> c_int,
    pub stream_reset: unsafe extern "C" fn(*mut EngineSession),
    pub stream_get_text: unsafe extern "C" fn(*const EngineSession, *mut StreamText) -> c_int,
    _lib: Library,
}

/// Engines loaded so far, by the file they came from. They are never unloaded:
/// the GPU modules register themselves for the life of the process, and would
/// be left pointing into a library that is gone.
static LOADED: Mutex<Vec<(PathBuf, &'static EngineApi)>> = Mutex::new(Vec::new());

impl EngineApi {
    pub fn load(explicit: Option<&Path>) -> Result<&'static Self, String> {
        Self::load_from(&candidates(explicit))
    }

    /// Tries every candidate in order, and on failure reports all of them.
    fn load_from(candidates: &[PathBuf]) -> Result<&'static Self, String> {
        let mut loaded = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
        let mut failures = Vec::with_capacity(candidates.len());

        for path in candidates {
            if let Some((_, api)) = loaded.iter().find(|(known, _)| known == path) {
                return Ok(api);
            }
            match open(path) {
                Ok(lib) => {
                    let api: &'static Self =
                        Box::leak(Box::new(unsafe { Self::from_library(lib) }?));
                    loaded.push((path.clone(), api));
                    return Ok(api);
                }
                Err(e) => failures.push(format!("{}: {e}", path.display())),
            }
        }

        Err(format!("transcribe.cpp not found: {}", failures.join("; ")))
    }

    unsafe fn from_library(lib: Library) -> Result<Self, String> {
        unsafe fn sym<T: Copy>(lib: &Library, name: &str) -> Result<T, String> {
            let symbol: Symbol<T> =
                unsafe { lib.get(name) }.map_err(|e| format!("symbol {name}: {e}"))?;
            Ok(*symbol)
        }

        unsafe {
            check_layout(sym(&lib, "transcribe_abi_struct_size")?)?;

            let log_set: unsafe extern "C" fn(Option<LogCallback>, *mut c_void) =
                sym(&lib, "transcribe_log_set")?;
            log_set(Some(forward_log), std::ptr::null_mut());

            Ok(Self {
                status_string: sym(&lib, "transcribe_status_string")?,
                init_backends_default: sym(&lib, "transcribe_init_backends_default")?,
                model_load_file: sym(&lib, "transcribe_model_load_file")?,
                model_free: sym(&lib, "transcribe_model_free")?,
                model_arch: sym(&lib, "transcribe_model_arch_string")?,
                model_backend: sym(&lib, "transcribe_model_backend")?,
                session_init: sym(&lib, "transcribe_session_init")?,
                session_free: sym(&lib, "transcribe_session_free")?,
                stream_params_init: sym(&lib, "transcribe_stream_params_init")?,
                stream_text_init: sym(&lib, "transcribe_stream_text_init")?,
                voxtral_ext_init: sym(&lib, "transcribe_voxtral_realtime_stream_ext_init")?,
                stream_begin: sym(&lib, "transcribe_stream_begin")?,
                stream_feed: sym(&lib, "transcribe_stream_feed")?,
                stream_finalize: sym(&lib, "transcribe_stream_finalize")?,
                stream_reset: sym(&lib, "transcribe_stream_reset")?,
                stream_get_text: sym(&lib, "transcribe_stream_get_text")?,
                _lib: lib,
            })
        }
    }

    pub fn check(&self, status: c_int, what: &str) -> Result<(), String> {
        if status == STATUS_OK {
            return Ok(());
        }
        let reason = unsafe { borrowed((self.status_string)(status)) };
        Err(format!("{what}: {reason}"))
    }
}

/// The engine is young and still changes its structs. A mismatch would not
/// crash right away but corrupt memory, so another version is refused.
fn check_layout(theirs: unsafe extern "C" fn(c_int) -> usize) -> Result<(), String> {
    let ours = [
        (ABI_STREAM_PARAMS, size_of::<StreamParams>()),
        (ABI_STREAM_TEXT, size_of::<StreamText>()),
        (ABI_EXT, size_of::<Ext>()),
    ];
    if ours.iter().all(|&(id, size)| unsafe { theirs(id) } == size) {
        Ok(())
    } else {
        Err("this version of transcribe.cpp is not supported, use 0.6.0".to_owned())
    }
}

/// # Safety
/// `text` is null or points to a NUL-terminated string.
pub unsafe fn borrowed(text: *const c_char) -> String {
    if text.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(text) }
        .to_string_lossy()
        .into_owned()
}

unsafe extern "C" fn forward_log(level: c_int, message: *const c_char, _: *mut c_void) {
    let message = unsafe { borrowed(message) };
    let message = message.trim_end();
    if message.is_empty() {
        return;
    }
    match level {
        LOG_ERROR => tracing::error!("transcribe.cpp: {message}"),
        LOG_WARN => tracing::warn!("transcribe.cpp: {message}"),
        _ => tracing::debug!("transcribe.cpp: {message}"),
    }
}

/// The engine is several libraries in one folder. By default Windows looks for
/// the others next to our executable, not next to the one being loaded.
#[cfg(target_os = "windows")]
fn open(path: &Path) -> Result<Library, libloading::Error> {
    use libloading::os::windows::{LOAD_WITH_ALTERED_SEARCH_PATH, Library as WindowsLibrary};

    if !path.is_absolute() {
        return unsafe { Library::new(path) };
    }
    unsafe { WindowsLibrary::load_with_flags(path, LOAD_WITH_ALTERED_SEARCH_PATH) }
        .map(Library::from)
}

#[cfg(not(target_os = "windows"))]
fn open(path: &Path) -> Result<Library, libloading::Error> {
    unsafe { Library::new(path) }
}

pub(super) fn lib_file_name() -> &'static str {
    #[cfg(target_os = "windows")]
    return "transcribe.dll";
    #[cfg(target_os = "macos")]
    return "libtranscribe.dylib";
    #[cfg(all(unix, not(target_os = "macos")))]
    return "libtranscribe.so";
}

fn candidates(explicit: Option<&Path>) -> Vec<PathBuf> {
    let name = lib_file_name();
    let mut out = Vec::new();

    if let Some(path) = explicit {
        out.push(if path.is_dir() {
            path.join(name)
        } else {
            path.to_path_buf()
        });
    }

    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        out.push(dir.join(name));
    }

    out.push(PathBuf::from(name));
    out
}
