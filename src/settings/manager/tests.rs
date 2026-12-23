use super::*;

struct TempConfig(PathBuf);

impl TempConfig {
    fn new(name: &str, content: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("omni_stt_{name}_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let config = Self(dir);
        std::fs::write(config.path(), content).unwrap();
        config
    }

    fn path(&self) -> PathBuf {
        self.0.join("omni.toml")
    }
}

impl Drop for TempConfig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Built by hand: `SettingsManager::new` would use the real system keychain.
fn manager(path: PathBuf, loaded: Loaded) -> SettingsManager {
    SettingsManager {
        key_storage: KeyStorage::PlainFile {
            reason: String::new(),
        },
        path,
        saved_settings: loaded.settings.clone(),
        settings: loaded.settings,
        unread: loaded.unread,
    }
}

#[cfg(windows)]
#[test]
fn a_config_locked_at_startup_survives_a_later_save() {
    use std::os::windows::fs::OpenOptionsExt;

    let original = "[ui]\nfont_size = 42\n";
    let config = TempConfig::new("locked", original);
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(config.path())
        .unwrap();
    let mut manager = manager(config.path(), load_or_default(&config.path()));
    drop(lock);

    assert!(manager.is_unread());
    assert!(!manager.is_unsaved_changes(), "exit would write defaults");

    manager.settings.ui.font_size = 30;
    manager.save().unwrap();

    let backup = std::fs::read_to_string(backup_path(&config.path())).unwrap();
    assert_eq!(backup, original);
    assert_eq!(
        load_or_default(&config.path()).settings.ui.font_size,
        30,
        "the new settings were not written"
    );
}

#[test]
fn a_config_that_cannot_be_backed_up_is_not_overwritten() {
    let config = TempConfig::new("no_backup", "[ui]\nfont_size = 42\n");
    // A folder in the way of the backup.
    std::fs::create_dir(backup_path(&config.path())).unwrap();
    let mut manager = manager(
        config.path(),
        Loaded {
            settings: SettingsApp::default(),
            unread: true,
        },
    );

    assert!(manager.save().is_err());
    assert_eq!(load_or_default(&config.path()).settings.ui.font_size, 42);
}

#[test]
fn a_malformed_config_is_backed_up() {
    let config = TempConfig::new("malformed", "[ui\nfont_size = 42");

    let loaded = load_or_default(&config.path());

    assert!(!loaded.unread);
    let backup = std::fs::read_to_string(backup_path(&config.path())).unwrap();
    assert_eq!(backup, "[ui\nfont_size = 42");
}
