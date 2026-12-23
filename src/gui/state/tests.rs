use super::*;
use crate::event::PipelineError;

fn in_overlay() -> StateManager {
    let mut manager = StateManager::new(false);
    manager.app_state = AppState::Overlay(Overlay::Stopped);
    manager
}

fn delay(manager: &StateManager) -> Duration {
    match manager.app_state() {
        AppState::Overlay(Overlay::WaitingForAudio { retry_at }) => {
            retry_at.saturating_duration_since(Instant::now())
        }
        _ => panic!("not waiting for audio"),
    }
}

#[test]
fn lost_audio_is_retried_from_the_overlay_ever_more_slowly() {
    let ctx = Context::default();
    let mut manager = in_overlay();

    manager.pipeline_stopped(&ctx, &StopReason::AudioEnded);
    let first = delay(&manager);
    for _ in 0..10 {
        manager.pipeline_stopped(&ctx, &StopReason::AudioEnded);
    }

    assert!(first <= Duration::from_secs(1));
    assert!(delay(&manager) > Duration::from_secs(10));
    assert_eq!(manager.tray_status(), TrayStatus::NoAudio);
}

#[test]
fn a_fatal_error_stops_without_leaving_the_overlay() {
    let mut manager = in_overlay();
    let reason = StopReason::Failed(PipelineError::FatalAPIError("bad key".into()));

    manager.pipeline_stopped(&Context::default(), &reason);

    assert!(matches!(
        manager.app_state(),
        AppState::Overlay(Overlay::Stopped)
    ));
    assert_eq!(manager.tray_status(), TrayStatus::Stopped);
}
