use super::ffi::VoskApi;
use std::path::{Path, PathBuf};
use tokio::sync::oneshot;

pub enum ProbeStatus<'a> {
    Checking,
    Ready(&'a Result<(), String>),
}

/// Caches whether libvosk can be loaded from a given path without blocking the
/// UI thread.
#[derive(Default)]
pub struct VoskProbe {
    cache: Option<(PathBuf, Result<(), String>)>,
    pending: Option<(PathBuf, oneshot::Receiver<Result<(), String>>)>,
}

impl VoskProbe {
    /// Reports whether libvosk is available at `library_path`.
    ///
    /// Probing opens a ~25 MB native library, so it runs on a blocking worker
    /// thread and notifies the UI via `on_done` when ready.
    pub fn check(
        &mut self,
        library_path: &Path,
        on_done: impl FnOnce() + Send + 'static,
    ) -> ProbeStatus<'_> {
        if let Some((probed_path, rx)) = &mut self.pending {
            match rx.try_recv() {
                Ok(status) => {
                    let path = probed_path.clone();
                    self.pending = None;
                    self.cache = Some((path, status));
                }
                Err(oneshot::error::TryRecvError::Closed) => {
                    let path = probed_path.clone();
                    self.pending = None;
                    self.cache = Some((path, Err("Vosk probe task failed".to_owned())));
                }
                Err(oneshot::error::TryRecvError::Empty) => {}
            }
        }

        let is_cached = self
            .cache
            .as_ref()
            .is_some_and(|(probed, _)| probed.as_path() == library_path);
        if is_cached {
            let Some((_, status)) = &self.cache else {
                unreachable!()
            };
            return ProbeStatus::Ready(status);
        }

        let is_pending = self
            .pending
            .as_ref()
            .is_some_and(|(probed, _)| probed.as_path() == library_path);
        if !is_pending {
            let path = library_path.to_path_buf();
            let probe_path = path.clone();
            let (tx, rx) = oneshot::channel();
            tokio::task::spawn_blocking(move || {
                let explicit = (!probe_path.as_os_str().is_empty()).then_some(probe_path.as_path());
                let status = VoskApi::load(explicit).map(|_| ());
                let _ = tx.send(status);
                on_done();
            });
            self.pending = Some((path, rx));
        }

        ProbeStatus::Checking
    }
}
