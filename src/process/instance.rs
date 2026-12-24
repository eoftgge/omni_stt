#[cfg(test)]
mod tests;

use crate::{APP_ID, TOOLTIP};
use std::fs::{File, TryLockError};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// A copy that is just quitting may need a moment for its last words.
const PATIENCE: Duration = Duration::from_secs(3);

/// Held for as long as the program runs. The system releases it even after a
/// crash, so there is no stale lock to clean up.
pub struct InstanceLock {
    _file: Option<File>,
}

/// `None` when another copy already works with the data in the current folder.
///
/// Two of them would pay for the same speech twice, mix their lines in one
/// transcript and overwrite each other's settings. Copies in different folders
/// share none of that and do not get in each other's way.
pub fn acquire() -> Option<InstanceLock> {
    let dir = std::env::current_dir().unwrap_or_default();
    acquire_at(&lock_path(&dir), PATIENCE)
}

/// Shown instead of the window, so the user knows where to look.
pub fn report_already_running() {
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Info)
        .set_title(TOOLTIP)
        .set_description(format!(
            "{TOOLTIP} is already running. Look for its icon in the tray."
        ))
        .show();
}

/// In the temporary folder rather than next to the config: that one may be
/// synced to a cloud, and a locked file there would never finish syncing.
fn lock_path(dir: &Path) -> PathBuf {
    let mut hasher = DefaultHasher::new();
    dir.canonicalize()
        .unwrap_or_else(|_| dir.to_owned())
        .hash(&mut hasher);
    std::env::temp_dir().join(format!("{APP_ID}-{:016x}.lock", hasher.finish()))
}

fn acquire_at(path: &Path, patience: Duration) -> Option<InstanceLock> {
    let deadline = Instant::now() + patience;
    let locked = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
        .and_then(|file| {
            loop {
                match file.try_lock() {
                    Ok(()) => return Ok(Some(file)),
                    Err(TryLockError::WouldBlock) if Instant::now() >= deadline => return Ok(None),
                    Err(TryLockError::WouldBlock) => {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    Err(TryLockError::Error(e)) => return Err(e),
                }
            }
        });

    match locked {
        Ok(Some(file)) => Some(InstanceLock { _file: Some(file) }),
        Ok(None) => None,
        // Not being able to check is no reason not to start.
        Err(e) => {
            eprintln!("Cannot lock {}: {e}", path.display());
            Some(InstanceLock { _file: None })
        }
    }
}
