use super::*;

#[test]
fn crashes_are_appended_and_the_folder_is_created() {
    let dir = std::env::temp_dir().join(format!("omni_stt_crash_{}", std::process::id()));
    let path = dir.join("logs").join("crash.log");

    record(&path, "first");
    record(&path, "second");

    let written = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(written.contains("first") && written.contains("second"));
}
