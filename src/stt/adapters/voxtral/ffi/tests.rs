use super::{EngineApi, candidates, check_layout, lib_file_name};
use std::ffi::c_int;
use std::path::PathBuf;

#[test]
fn load_reports_every_path_it_tried() {
    let missing = [
        PathBuf::from("/omni_stt_no_such_dir/libtranscribe.so"),
        PathBuf::from("/omni_stt_also_missing/libtranscribe.so"),
    ];

    let Err(err) = EngineApi::load_from(&missing) else {
        panic!("the engine loaded from a path that cannot exist");
    };

    for path in &missing {
        assert!(err.contains(&path.display().to_string()), "{err}");
    }
}

#[test]
fn explicit_directory_gets_the_platform_file_name() {
    let dir = std::env::temp_dir();

    assert_eq!(
        candidates(Some(&dir)).first(),
        Some(&dir.join(lib_file_name()))
    );
}

#[test]
fn an_engine_with_other_structs_is_refused() {
    unsafe extern "C" fn grown(_: c_int) -> usize {
        4096
    }

    assert!(check_layout(grown).is_err());
}
