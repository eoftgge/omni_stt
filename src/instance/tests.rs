use super::*;

fn temp_lock(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("omni_stt_{name}_{}.lock", std::process::id()))
}

#[test]
fn a_second_copy_is_refused_until_the_first_one_quits() {
    let path = temp_lock("second");
    let first = acquire_at(&path, Duration::ZERO).unwrap();

    assert!(acquire_at(&path, Duration::ZERO).is_none());
    drop(first);

    assert!(acquire_at(&path, Duration::ZERO).is_some());
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_copy_that_is_quitting_is_waited_for() {
    let path = temp_lock("quitting");
    let first = acquire_at(&path, Duration::ZERO).unwrap();
    let quitting = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        drop(first);
    });

    assert!(acquire_at(&path, Duration::from_secs(10)).is_some());
    quitting.join().unwrap();
    let _ = std::fs::remove_file(&path);
}

#[test]
fn copies_in_different_folders_do_not_collide() {
    let here = std::env::current_dir().unwrap();
    assert_eq!(lock_path(&here), lock_path(&here));
    assert_ne!(lock_path(&here), lock_path(&std::env::temp_dir()));
}

#[test]
fn a_lock_that_cannot_be_checked_does_not_prevent_the_start() {
    let nowhere = std::env::temp_dir().join("no_such_folder_omni").join("x");
    assert!(acquire_at(&nowhere, Duration::ZERO).is_some());
}
