use super::*;

#[test]
fn trace_covers_this_crate_but_not_the_websocket_frames() {
    let filter = level_filter(Level::TRACE);

    assert!(filter.would_enable("omni_stt::stt::worker", &Level::TRACE));
    assert!(!filter.would_enable("tungstenite::protocol", &Level::DEBUG));
    assert!(filter.would_enable("tungstenite::protocol", &Level::WARN));
}

#[test]
fn error_level_silences_dependency_warnings_too() {
    let filter = level_filter(Level::ERROR);

    assert!(!filter.would_enable("omni_stt::audio", &Level::WARN));
    assert!(!filter.would_enable("wgpu_core::device", &Level::WARN));
    assert!(filter.would_enable("wgpu_core::device", &Level::ERROR));
}
