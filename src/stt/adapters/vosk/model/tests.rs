use super::*;

#[test]
fn plain_paths_stay_as_they_are() {
    let path = "models/vosk-model-small-ru-0.22";

    assert_eq!(
        encode(Path::new(path)).as_deref(),
        CString::new(path).ok().as_deref()
    );
}

#[test]
fn a_path_that_cannot_be_passed_is_refused() {
    assert_eq!(encode(Path::new("models/a\0b")), None);
}

/// Whatever the code page here is, letters are either kept or refused.
#[cfg(windows)]
#[test]
fn letters_are_never_replaced_with_others() {
    for name in ["модель", "模型", "modèle"] {
        if let Some(encoded) = encode(Path::new(name)) {
            assert!(!encoded.as_bytes().contains(&b'?'), "{name}");
            assert!(encoded.as_bytes() != b"modele", "{name}");
        }
    }
}
