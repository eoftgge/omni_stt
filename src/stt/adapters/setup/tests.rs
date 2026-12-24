use super::*;
use flate2::Compression;
use flate2::write::GzEncoder;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

const FILES: [&str; 2] = ["engine.dll", "licenses/LICENSE"];

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("omni_stt_setup_{name}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_tar(path: &Path) {
    let file = File::create(path).unwrap();
    let mut builder = tar::Builder::new(GzEncoder::new(file, Compression::fast()));
    for name in FILES {
        let mut header = tar::Header::new_gnu();
        header.set_size(3);
        header.set_mode(0o644);
        header.set_cksum();
        builder
            .append_data(&mut header, format!("some-platform/{name}"), &b"abc"[..])
            .unwrap();
    }
    builder.into_inner().unwrap().finish().unwrap();
}

fn write_zip(path: &Path, names: &[&str]) {
    let mut writer = ZipWriter::new(File::create(path).unwrap());
    for name in names {
        writer
            .start_file(*name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"abc").unwrap();
    }
    writer.finish().unwrap();
}

#[test]
fn the_folder_inside_an_archive_gets_the_given_name() {
    for archive in ["engine.tar.gz", "engine.zip"] {
        let dir = temp(archive);
        let path = dir.join(archive);
        if archive.ends_with("zip") {
            write_zip(
                &path,
                &FILES
                    .map(|name| format!("some-platform/{name}"))
                    .each_ref()
                    .map(String::as_str),
            );
        } else {
            write_tar(&path);
        }

        unpack(&path, &dir, "engine-0.6.0", &Progress::default()).unwrap();

        let target = dir.join("engine-0.6.0");
        for name in FILES {
            assert_eq!(fs::read(target.join(name)).unwrap(), b"abc", "{archive}");
        }
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2, "{archive}");
        fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_zip_cannot_write_outside_its_folder() {
    let dir = temp("escape");
    let archive = dir.join("bad.zip");
    write_zip(&archive, &["model/ok", "../../escaped"]);

    let result = unpack(&archive, &dir, "model", &Progress::default());

    assert!(matches!(result, Err(Failure::Failed(_))));
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn cancelled_unpacking_leaves_only_the_archive() {
    let dir = temp("cancel");
    let archive = dir.join("model.zip");
    write_zip(&archive, &["model/ok"]);
    let progress = Progress::default();
    progress.cancel();

    let result = unpack(&archive, &dir, "model", &progress);

    assert_eq!(result, Err(Failure::Cancelled));
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn what_is_installed_is_not_downloaded_again() {
    static MODEL: Package = Package {
        asset: Asset {
            // nothing listens there
            url: "http://127.0.0.1:9/",
            file_name: "model.zip",
            size: 7,
            sha256: "",
        },
        contents: Contents::Folder("model"),
    };
    let dir = temp("installed");
    fs::create_dir(dir.join("model")).unwrap();
    let progress = Arc::default();

    assert_eq!(MODEL.install(&dir, &progress), Ok(dir.join("model")));
    assert_eq!(progress.done(), 7);
    fs::remove_dir_all(dir).unwrap();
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
