//! Fetches what the offline engines need, so that nobody has to look for it.

#[cfg(test)]
mod tests;

use crate::stt::download::{Asset, Failure, Progress, fetch};
use flate2::read::GzDecoder;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};
use zip::ZipArchive;

/// How often the shown speed is worked out anew.
const SPEED_PERIOD: Duration = Duration::from_secs(1);

pub struct Package {
    pub asset: Asset,
    pub contents: Contents,
}

pub enum Contents {
    /// The download itself.
    File,
    /// An archive with a single folder in it, which gets this name.
    Folder(&'static str),
    /// The same, but all that matters is one file from it.
    FileIn {
        folder: &'static str,
        name: &'static str,
    },
}

impl Package {
    /// Where it is once installed into `dir`.
    pub fn path_in(&self, dir: &Path) -> PathBuf {
        match self.contents {
            Contents::File => dir.join(self.asset.file_name),
            Contents::Folder(folder) => dir.join(folder),
            Contents::FileIn { folder, name } => dir.join(folder).join(name),
        }
    }

    fn install(&self, dir: &Path, progress: &Arc<Progress>) -> Result<PathBuf, Failure> {
        let path = self.path_in(dir);
        let folder = match self.contents {
            Contents::File => return fetch(&self.asset, dir, progress),
            Contents::Folder(folder) | Contents::FileIn { folder, .. } => folder,
        };
        if path.exists() {
            progress.add(self.asset.size);
            return Ok(path);
        }

        let archive = fetch(&self.asset, dir, progress)?;
        unpack(&archive, dir, folder, progress)?;
        let _ = fs::remove_file(&archive);
        if path.exists() {
            Ok(path)
        } else {
            Err(Failure::Failed(format!(
                "{} is not in {}",
                path.display(),
                self.asset.file_name
            )))
        }
    }
}

/// What is still missing.
#[derive(Clone, Copy, Default)]
pub struct Needed {
    pub model: Option<&'static Package>,
    pub library: Option<&'static Package>,
}

impl Needed {
    pub fn is_nothing(self) -> bool {
        self.model.is_none() && self.library.is_none()
    }

    pub fn size(self) -> u64 {
        [self.model, self.library]
            .into_iter()
            .flatten()
            .map(|package| package.asset.size)
            .sum()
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
                    tracing::error!("Download: {reason}");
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

/// The folder the user has chosen, or `models` next to the config, where the
/// app keeps everything else.
pub fn download_dir(chosen: &Path) -> PathBuf {
    if chosen.as_os_str().is_empty() {
        std::env::current_dir().unwrap_or_default().join("models")
    } else {
        chosen.to_path_buf()
    }
}

fn run(
    needed: Needed,
    dir: &Path,
    progress: &Arc<Progress>,
    send: &impl Fn(SetupEvent),
) -> Result<(), Failure> {
    if let Some(library) = needed.library {
        send(SetupEvent::Library(library.install(dir, progress)?));
    }
    if let Some(model) = needed.model {
        send(SetupEvent::Model(model.install(dir, progress)?));
    }
    Ok(())
}

/// The archive holds a single folder, which becomes `dir/folder`. It is
/// unpacked beside it first, so that `folder` is never there half-filled.
fn unpack(archive: &Path, dir: &Path, folder: &str, progress: &Progress) -> Result<(), Failure> {
    let target = dir.join(folder);
    let temporary = dir.join(format!("{folder}.unpacking"));
    if temporary.exists() {
        fs::remove_dir_all(&temporary).map_err(Failure::io("Cannot replace", &temporary))?;
    }
    let file = File::open(archive).map_err(Failure::io("Cannot read", archive))?;
    let unpacked = if archive.extension().is_some_and(|ext| ext == "zip") {
        unpack_zip(file, &temporary, progress)
    } else {
        tar::Archive::new(GzDecoder::new(file))
            .unpack(&temporary)
            .map_err(Failure::io("Cannot unpack into", &temporary))
    };
    if let Err(e) = unpacked {
        // An unpacked model takes gigabytes; do not leave half of one behind.
        let _ = fs::remove_dir_all(&temporary);
        return Err(e);
    }

    let inner = fs::read_dir(&temporary)
        .map_err(Failure::io("Cannot read", &temporary))?
        .flatten()
        .map(|entry| entry.path())
        .find(|path| path.is_dir())
        .ok_or_else(|| Failure::Failed(format!("{} is empty", archive.display())))?;
    fs::rename(&inner, &target).map_err(Failure::io("Cannot save", &target))?;
    let _ = fs::remove_dir_all(&temporary);
    Ok(())
}

/// By hand, because a large model takes long enough to be cancelled halfway.
fn unpack_zip(file: File, into: &Path, progress: &Progress) -> Result<(), Failure> {
    let broken = |e: zip::result::ZipError| Failure::Failed(format!("Cannot unpack: {e}"));
    let mut archive = ZipArchive::new(file).map_err(broken)?;
    let mut buffer = vec![0; 1024 * 1024];
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(broken)?;
        // `None` for a name that would end up outside the folder.
        let Some(name) = entry.enclosed_name() else {
            return Err(Failure::Failed("Cannot unpack: a bad file name".to_owned()));
        };
        let path = into.join(name);
        if entry.is_dir() {
            fs::create_dir_all(&path).map_err(Failure::io("Cannot create", &path))?;
            continue;
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(Failure::io("Cannot create", parent))?;
        }
        let mut out = File::create(&path).map_err(Failure::io("Cannot write", &path))?;
        loop {
            if progress.is_cancelled() {
                return Err(Failure::Cancelled);
            }
            let read = entry
                .read(&mut buffer)
                .map_err(Failure::io("Cannot unpack", &path))?;
            if read == 0 {
                break;
            }
            out.write_all(&buffer[..read])
                .map_err(Failure::io("Cannot write", &path))?;
        }
    }
    Ok(())
}
