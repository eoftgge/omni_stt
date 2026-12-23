use super::*;
use crate::event::{PipelineError, TranscriptData};
use tokio::sync::mpsc::{Sender, channel};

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

fn running() -> (Sender<PipelineEvent>, StateManager) {
    let (tx, rx) = channel(8);
    let mut manager = StateManager::new(false);
    manager.app_state = AppState::Overlay(manager.running(Pipeline::fake(rx)));
    (tx, manager)
}

fn said(text: &str) -> PipelineEvent {
    PipelineEvent::Transcript(TranscriptData {
        text: text.into(),
        speaker: None,
    })
}

fn logged(store: &mut TranscriptionStore) -> Vec<String> {
    store.take_completed().map(|block| block.text).collect()
}

#[test]
fn words_that_arrive_after_a_stop_are_still_logged() {
    let ctx = Context::default();
    let mut store = TranscriptionStore::new(8);
    let (tx, mut manager) = running();
    store.update(TranscriptData {
        text: "first".into(),
        speaker: None,
    });

    manager.begin_finishing(&mut store);
    assert!(matches!(manager.app_state(), AppState::Settings));
    manager.poll_finishing(&ctx, &mut store);
    assert!(logged(&mut store).is_empty(), "closed too early");

    tx.try_send(said(" and last")).unwrap();
    tx.try_send(PipelineEvent::Stopped(StopReason::AudioEnded))
        .unwrap();
    manager.poll_finishing(&ctx, &mut store);

    assert_eq!(logged(&mut store), ["first and last"]);
    assert!(manager.finishing.is_none());
}

#[test]
fn exit_waits_for_the_last_words_but_not_forever() {
    let mut store = TranscriptionStore::new(8);
    let (tx, mut manager) = running();
    tx.try_send(said("last")).unwrap();

    let started = Instant::now();
    manager.finish_now(&mut store);

    assert_eq!(logged(&mut store), ["last"]);
    assert!(started.elapsed() < FINISH_TIMEOUT * 2);
}
