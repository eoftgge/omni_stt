//! Fetches what Voxtral needs, so that nobody has to look for it.

#[cfg(test)]
mod tests;

use super::ffi::lib_file_name;
use crate::download::{Asset, Failure, Progress, fetch};
use flate2::read::GzDecoder;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

const MODEL: Asset = Asset {
    url: "https://huggingface.co/handy-computer/Voxtral-Mini-4B-Realtime-2602-gguf/resolve/7fd3d424fc558edca2c53808578b0541ef52a81a/Voxtral-Mini-4B-Realtime-2602-Q4_K_M.gguf",
    file_name: "Voxtral-Mini-4B-Realtime-2602-Q4_K_M.gguf",
    size: 2_830_493_984,
    sha256: "39dc1f65539373a406edea7490505822d77c12edff521744678717eef4da4723",
};

const ENGINE_DIR: &str = "transcribe.cpp-0.6.0";

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
const ENGINE: Option<Asset> = Some(Asset {
    url: "https://github.com/handy-computer/transcribe.cpp/releases/download/v0.6.0/transcribe-native-0.6.0-windows-x86_64-cpu-vulkan.tar.gz",
    file_name: "transcribe-native-0.6.0-windows-x86_64-cpu-vulkan.tar.gz",
    size: 18_044_508,
    sha256: "d30604227513b5b6545544940806379b5d4e2349efd47265d4db6611cdab453f",
});
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
const ENGINE: Option<Asset> = Some(Asset {
    url: "https://github.com/handy-computer/transcribe.cpp/releases/download/v0.6.0/transcribe-native-0.6.0-linux-x86_64-cpu-vulkan.tar.gz",
    file_name: "transcribe-native-0.6.0-linux-x86_64-cpu-vulkan.tar.gz",
    size: 22_614_272,
    sha256: "6c5825c73f98f7413c66450fabb31e9c3213434f9491356aa78e09ea8964da6d",
});
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
const ENGINE: Option<Asset> = Some(Asset {
    url: "https://github.com/handy-computer/transcribe.cpp/releases/download/v0.6.0/transcribe-native-0.6.0-macos-arm64-metal.tar.gz",
    file_name: "transcribe-native-0.6.0-macos-arm64-metal.tar.gz",
    size: 2_823_711,
    sha256: "fd0449374270bf29e38669dbb503d9ab646b0ee6f04a6fff208f2e76c41bde2a",
});
#[cfg(not(any(
    all(target_os = "windows", target_arch = "x86_64"),
    all(target_os = "linux", target_arch = "x86_64"),
    all(target_os = "macos", target_arch = "aarch64"),
)))]
const ENGINE: Option<Asset> = None;

/// How often the shown speed is worked out anew.
const SPEED_PERIOD: Duration = Duration::from_secs(1);

/// What is still missing.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Needed {
    pub model: bool,
    pub library: bool,
}

impl Needed {
    /// The library is only built for some platforms.
    pub fn downloadable(self) -> Self {
        Self {
            library: self.library && ENGINE.is_some(),
            ..self
        }
    }

    pub fn is_nothing(self) -> bool {
        !self.model && !self.library
    }

    pub fn size(self) -> u64 {
        let library = ENGINE
            .filter(|_| self.library)
            .map_or(0, |asset| asset.size);
        library + if self.model { MODEL.size } else { 0 }
    }
}

pub enum SetupEvent {
    Library(PathBuf),
    Model(PathBuf),
    /// Always the last one. `None` when all went well or it was cancelled.
    Ended(Option<String>),
}

/// A download in the background.
pub struct Setup {
    progress: Arc<Progress>,
    events: Receiver<SetupEvent>,
    total: u64,
    speed: Speed,
}

impl Setup {
    pub fn start(needed: Needed, dir: PathBuf, on_event: impl Fn() + Send + 'static) -> Self {
        let progress = Arc::new(Progress::default());
        let (tx, events) = channel();
        let thread_progress = Arc::clone(&progress);
        std::thread::spawn(move || {
            let send = |event| {
                let _ = tx.send(event);
                on_event();
            };
            let error = match run(needed, &dir, &thread_progress, &send) {
                Ok(()) | Err(Failure::Cancelled) => None,
                Err(Failure::Failed(reason)) => {
                    tracing::error!("Voxtral download: {reason}");
                    Some(reason)
                }
            };
            send(SetupEvent::Ended(error));
        });
        Self {
            progress,
            events,
            total: needed.size(),
            speed: Speed::default(),
        }
    }

    pub fn poll(&mut self) -> Option<SetupEvent> {
        match self.events.try_recv() {
            Ok(event) => Some(event),
            Err(TryRecvError::Empty) => None,
            // It cannot end without saying so, unless it panicked.
            Err(TryRecvError::Disconnected) => Some(SetupEvent::Ended(Some(
                "The download has crashed".to_owned(),
            ))),
        }
    }

    pub fn cancel(&self) {
        self.progress.cancel();
    }

    pub fn is_cancelled(&self) -> bool {
        self.progress.is_cancelled()
    }

    pub fn done(&self) -> u64 {
        self.progress.done()
    }

    pub fn total(&self) -> u64 {
        self.total
    }

    /// Bytes per second.
    pub fn speed(&mut self) -> u64 {
        self.speed.update(Instant::now(), self.progress.done())
    }
}

#[derive(Default)]
struct Speed {
    last: Option<(Instant, u64)>,
    value: u64,
}

impl Speed {
    fn update(&mut self, now: Instant, done: u64) -> u64 {
        let Some((since, before)) = self.last else {
            self.last = Some((now, done));
            return 0;
        };
        let elapsed = now.duration_since(since);
        if elapsed >= SPEED_PERIOD {
            let current = (done.saturating_sub(before) as f64 / elapsed.as_secs_f64()) as u64;
            // Parts arrive unevenly, so the number would jump without this.
            self.value = if self.value == 0 {
                current
            } else {
                (self.value * 2 + current) / 3
            };
            self.last = Some((now, done));
        }
        self.value
    }
}

/// `models` next to the config, where the app keeps everything else.
pub fn default_dir() -> PathBuf {
    std::env::current_dir().unwrap_or_default().join("models")
}

fn run(
    needed: Needed,
    dir: &Path,
    progress: &Arc<Progress>,
    send: &impl Fn(SetupEvent),
) -> Result<(), Failure> {
    if needed.library
        && let Some(asset) = &ENGINE
    {
        send(SetupEvent::Library(install_engine(asset, dir, progress)?));
    }
    if needed.model {
        send(SetupEvent::Model(fetch(&MODEL, dir, progress)?));
    }
    Ok(())
}

fn install_engine(asset: &Asset, dir: &Path, progress: &Arc<Progress>) -> Result<PathBuf, Failure> {
    let target = dir.join(ENGINE_DIR);
    let library = target.join(lib_file_name());
    if library.is_file() {
        progress.add(asset.size);
        return Ok(library);
    }

    let archive = fetch(asset, dir, progress)?;
    unpack(&archive, &target)?;
    let _ = fs::remove_file(&archive);
    if library.is_file() {
        Ok(library)
    } else {
        Err(Failure::Failed(format!(
            "No {} in {}",
            lib_file_name(),
            asset.file_name
        )))
    }
}

/// The archive holds a single folder, which becomes `target`. It is unpacked
/// beside it first, so that `target` is never there half-filled.
fn unpack(archive: &Path, target: &Path) -> Result<(), Failure> {
    let temporary = target.with_extension("unpacking");
    if temporary.exists() {
        fs::remove_dir_all(&temporary).map_err(Failure::io("Cannot replace", &temporary))?;
    }
    let file = File::open(archive).map_err(Failure::io("Cannot read", archive))?;
    tar::Archive::new(GzDecoder::new(file))
        .unpack(&temporary)
        .map_err(Failure::io("Cannot unpack into", &temporary))?;

    let folder = fs::read_dir(&temporary)
        .map_err(Failure::io("Cannot read", &temporary))?
        .flatten()
        .map(|entry| entry.path())
        .find(|path| path.is_dir())
        .ok_or_else(|| Failure::Failed(format!("{} is empty", archive.display())))?;
    fs::rename(&folder, target).map_err(Failure::io("Cannot save", target))?;
    let _ = fs::remove_dir_all(&temporary);
    Ok(())
}
