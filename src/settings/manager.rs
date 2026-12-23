#[cfg(test)]
mod tests;

use crate::errors::OmniSttErrors;
use crate::settings::SettingsApp;
use crate::settings::general::SettingsGeneral;
use crate::settings::secret::Secret;
use crate::settings::{KeyStorage, keystore};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// What the context field used to be filled with by default. It went to the
/// provider as a real hint, so configs that still hold it are cleaned up.
const PLACEHOLDER_CONTEXT: &str = "some kind context";

/// An antivirus or a sync client can hold the file for a moment.
const READ_ATTEMPTS: u32 = 3;
const READ_RETRY_DELAY: Duration = Duration::from_millis(150);

fn write_atomic(path: &Path, content: &str) -> std::io::Result<()> {
    let tmp = path.with_extension(format!("toml.{}.tmp", std::process::id()));

    let result = (|| {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(content.as_bytes())?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, path)
    })();

    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

struct Loaded {
    settings: SettingsApp,
    /// The file is there, but `settings` are defaults and no copy of it exists.
    unread: bool,
}

fn backup_path(path: &Path) -> PathBuf {
    path.with_extension("toml.bak")
}

fn recover_from_broken(path: &Path, content: &[u8], err: toml::de::Error) -> Loaded {
    let backup = backup_path(path);
    let written = std::fs::write(&backup, content);
    match &written {
        Ok(_) => tracing::error!(
            "Config at {} is malformed: {}. Backed up to {} (may contain a plaintext API key) and continuing with defaults.",
            path.display(),
            err,
            backup.display()
        ),
        Err(write_err) => tracing::error!(
            "Config at {} is malformed: {}. Could not back up ({}); leaving file untouched.",
            path.display(),
            err,
            write_err
        ),
    }

    Loaded {
        settings: SettingsApp::default(),
        unread: written.is_err(),
    }
}

fn read_with_retries(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut attempt = 1;
    loop {
        match std::fs::read(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound && attempt < READ_ATTEMPTS => {
                attempt += 1;
                std::thread::sleep(READ_RETRY_DELAY);
            }
            result => return result,
        }
    }
}

fn load_or_default(path: &Path) -> Loaded {
    let settings = match read_with_retries(path) {
        Ok(content) => match toml::from_slice(&content) {
            Ok(settings) => settings,
            Err(err) => return recover_from_broken(path, &content, err),
        },
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            let settings = SettingsApp::default();
            if let Ok(content) = toml::to_string_pretty(&settings) {
                let _ = std::fs::write(path, content);
            }
            tracing::info!("Config isn't found. Created a new file {:?}", path);
            settings
        }
        Err(e) => {
            tracing::error!("Failed to read config at {:?}: {}", path, e);
            return Loaded {
                settings: SettingsApp::default(),
                unread: true,
            };
        }
    };

    Loaded {
        settings,
        unread: false,
    }
}

pub fn logging_settings(path: impl AsRef<Path>) -> SettingsGeneral {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|content| toml::from_str::<SettingsApp>(&content).ok())
        .map(|settings| settings.general)
        .unwrap_or_default()
}

pub struct SettingsManager {
    pub(crate) key_storage: KeyStorage,
    pub settings: SettingsApp,
    path: PathBuf,
    saved_settings: SettingsApp,
    /// The file on disk was never read; see `Loaded::unread`.
    unread: bool,
}

impl SettingsManager {
    pub fn new(path: impl AsRef<Path>) -> Self {
        let path = path.as_ref().to_path_buf();
        let Loaded {
            mut settings,
            unread,
        } = load_or_default(&path);
        if settings.provider.soniox.context == PLACEHOLDER_CONTEXT {
            settings.provider.soniox.context.clear();
        }
        let file_key = std::mem::take(&mut settings.provider.soniox.api_key);
        let stored = keystore::load();
        let key_storage = match &stored {
            Ok(_) => KeyStorage::Keyring,
            Err(e) => {
                tracing::warn!("System key storage unavailable: {e}");
                KeyStorage::PlainFile {
                    reason: e.to_string(),
                }
            }
        };

        let keyring_in_use = matches!(key_storage, KeyStorage::Keyring)
            && !settings.provider.soniox.store_key_in_file;
        // In keyring mode every save blanks the key in the file, so a key found
        // there was written by hand and is newer than the keychain's.
        let migrate = keyring_in_use && !file_key.is_empty();
        settings.provider.soniox.api_key = match stored {
            Ok(Some(key)) if keyring_in_use && !migrate => Secret(key),
            _ => file_key,
        };

        let saved_settings = settings.clone();
        let mut manager = Self {
            path,
            settings,
            key_storage,
            saved_settings,
            unread,
        };

        if migrate {
            match manager.save() {
                Ok(()) => {
                    tracing::info!("API key moved to the system keychain");
                    manager.remove_backup();
                }
                Err(e) => tracing::error!("Failed to move API key to the system keychain: {e}"),
            }
        }

        manager
    }

    pub fn key_storage(&self) -> &KeyStorage {
        &self.key_storage
    }

    pub fn is_unsaved_changes(&self) -> bool {
        self.settings != self.saved_settings
    }

    /// True when the settings in use are defaults standing in for a config that
    /// exists but could not be read.
    pub fn is_unread(&self) -> bool {
        self.unread
    }

    pub fn save(&mut self) -> Result<(), OmniSttErrors> {
        // The write is atomic, but that only means the old content is replaced
        // whole. Nobody has seen that content yet, so keep a copy of it.
        if self.unread {
            match std::fs::copy(&self.path, backup_path(&self.path)) {
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
            self.unread = false;
        }

        let mut to_write = self.settings.clone();

        match self.key_storage {
            KeyStorage::Keyring if !self.settings.provider.soniox.store_key_in_file => {
                let key = &self.settings.provider.soniox.api_key;
                if key.is_empty() {
                    let _ = keystore::delete();
                } else {
                    keystore::store(key)?;
                }
                to_write.provider.soniox.api_key = Default::default();
            }
            // Kept in the file by choice: don't leave a stale second copy
            // behind in the keychain.
            KeyStorage::Keyring => {
                let _ = keystore::delete();
            }
            KeyStorage::PlainFile { .. } => {}
        }

        write_atomic(&self.path, &toml::to_string_pretty(&to_write)?)?;
        self.saved_settings = self.settings.clone();
        Ok(())
    }

    fn remove_backup(&self) {
        let backup = backup_path(&self.path);
        if backup.exists() {
            tracing::warn!(
                "Removing {} — it may contain a plaintext API key",
                backup.display()
            );
            let _ = std::fs::remove_file(&backup);
        }
    }
}
