use super::*;
use flate2::Compression;
use flate2::write::GzEncoder;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("omni_stt_setup_{name}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn the_folder_inside_the_archive_becomes_the_engine_folder() {
    let dir = temp("unpack");
    let archive = dir.join("engine.tar.gz");
    let mut builder = tar::Builder::new(GzEncoder::new(
        File::create(&archive).unwrap(),
        Compression::fast(),
    ));
    for name in ["transcribe.dll", "licenses/LICENSE"] {
        let mut header = tar::Header::new_gnu();
        header.set_size(3);
        header.set_mode(0o644);
        header.set_cksum();
        builder
            .append_data(&mut header, format!("some-platform/{name}"), &b"abc"[..])
            .unwrap();
    }
    builder.into_inner().unwrap().finish().unwrap();

    let target = dir.join(ENGINE_DIR);
    unpack(&archive, &target).unwrap();

    assert_eq!(fs::read(target.join("transcribe.dll")).unwrap(), b"abc");
    assert!(target.join("licenses/LICENSE").is_file());
    assert!(!target.with_extension("unpacking").exists());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn only_what_is_missing_counts_towards_the_size() {
    let needed = |model, library| Needed { model, library }.size();

    assert_eq!(needed(false, false), 0);
    assert_eq!(needed(true, false), MODEL.size);
    assert_eq!(needed(true, true), MODEL.size + needed(false, true));
}

#[test]
fn speed_is_bytes_per_second() {
    let mut speed = Speed::default();
    let start = Instant::now();

    assert_eq!(speed.update(start, 1_000), 0);
    assert_eq!(speed.update(start + Duration::from_secs(2), 5_000), 2_000);
    // too soon to tell anything new
    assert_eq!(
        speed.update(start + Duration::from_millis(2_100), 9_000),
        2_000
    );
}
