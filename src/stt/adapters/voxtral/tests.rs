use super::*;
use std::time::Duration;

/// Answers every chunk with the next prepared text.
#[derive(Default)]
struct Scripted {
    texts: Vec<&'static str>,
    rest: &'static str,
    accepted: usize,
    fail: bool,
}

impl Recognizer for Scripted {
    fn accept(&mut self, _: &[i16]) -> Result<String, String> {
        if self.fail {
            return Err("device lost".to_owned());
        }
        let text = self.texts.get(self.accepted).copied().unwrap_or_default();
        self.accepted += 1;
        Ok(text.to_owned())
    }

    fn settle(&mut self) -> Result<String, String> {
        Ok(std::mem::take(&mut self.rest).to_owned())
    }

    fn reset(&mut self) {}
}

/// Runs the loop over commands that are all queued before it starts.
fn run(
    recognizer: &mut Scripted,
    commands: Vec<Command>,
) -> Vec<Result<PipelineEvent, PipelineError>> {
    let (tx, rx) = channel(QUEUE);
    for command in commands {
        assert!(tx.try_send(command).is_ok());
    }
    drop(tx);
    let (events_tx, mut events) = channel(QUEUE);
    run_recognition_loop(recognizer, rx, &events_tx, &AtomicBool::new(false));
    drop(events_tx);
    std::iter::from_fn(|| events.try_recv().ok()).collect()
}

fn text(events: &[Result<PipelineEvent, PipelineError>]) -> String {
    events
        .iter()
        .filter_map(|event| match event {
            Ok(PipelineEvent::Transcript(data)) => Some(data.text.as_str()),
            _ => None,
        })
        .collect()
}

fn audio() -> Command {
    Command::Audio(vec![0; 4])
}

#[test]
fn a_pause_separates_what_is_said_around_it() {
    let mut recognizer = Scripted {
        texts: vec![" Hello", " the", "re.", " And", " again."],
        ..Default::default()
    };

    let events = run(
        &mut recognizer,
        vec![audio(), audio(), audio(), Command::Settle, audio(), audio()],
    );

    assert_eq!(text(&events), "Hello there. And again.");
}

#[test]
fn finish_hands_over_the_last_words_and_ends_the_session() {
    let mut recognizer = Scripted {
        texts: vec!["The last"],
        rest: " words.",
        ..Default::default()
    };

    let events = run(&mut recognizer, vec![audio(), Command::Finish]);

    assert_eq!(text(&events), "The last words.");
    assert!(matches!(
        events.last(),
        Some(Ok(PipelineEvent::Disconnected))
    ));
}

#[test]
fn a_failure_ends_the_session_so_that_a_new_one_is_opened() {
    let mut recognizer = Scripted {
        fail: true,
        ..Default::default()
    };

    let events = run(&mut recognizer, vec![audio(), audio()]);

    assert_eq!(events.len(), 1);
    assert!(matches!(&events[0], Err(e) if e.is_reconnect()));
}

#[test]
fn a_slow_computer_skips_to_the_latest_audio_and_says_so_once() {
    let mut recognizer = Scripted::default();
    let mut commands: Vec<_> = (0..60).map(|_| audio()).collect();
    commands.push(Command::Finish);

    let events = run(&mut recognizer, commands);

    let warnings = events
        .iter()
        .filter(|event| matches!(event, Ok(PipelineEvent::Warning(_))))
        .count();
    assert_eq!(warnings, 1);
    assert_eq!(recognizer.accepted, KEPT_BACKLOG - 1);
    assert!(matches!(
        events.last(),
        Some(Ok(PipelineEvent::Disconnected))
    ));
}

#[tokio::test]
async fn dropping_a_session_frees_the_model_for_the_next_one() {
    let backend = VoxtralBackend {
        recognizer: Arc::new(Mutex::new(Scripted {
            texts: vec!["one", "two"],
            ..Default::default()
        })),
    };

    let mut first = backend.connect().await.ok().unwrap();
    first.send(&[0; 8]).await.unwrap();
    assert!(matches!(
        first.recv_event().await,
        Ok(PipelineEvent::Transcript(data)) if data.text == "one"
    ));
    drop(first);

    let mut second = backend.connect().await.ok().unwrap();
    second.send(&[0; 8]).await.unwrap();
    let event = tokio::time::timeout(Duration::from_secs(5), second.recv_event()).await;
    assert!(matches!(
        event,
        Ok(Ok(PipelineEvent::Transcript(data))) if data.text == "two"
    ));
}

/// The real engine on real speech. Needs a model, so it only runs by hand:
/// `VOXTRAL_LIBRARY=dir VOXTRAL_MODEL=x.gguf VOXTRAL_PCM=x.raw cargo test
/// --release real_speech -- --ignored --nocapture`, where the sound is 16 kHz
/// mono s16le.
#[tokio::test]
#[ignore]
async fn real_speech() {
    let path = |name| std::path::PathBuf::from(std::env::var(name).unwrap());
    let settings = VoxtralSettings {
        model_path: path("VOXTRAL_MODEL"),
        library_path: path("VOXTRAL_LIBRARY"),
        ..Default::default()
    };
    let pcm = std::fs::read(path("VOXTRAL_PCM")).unwrap();

    let start = std::time::Instant::now();
    let backend = VoxtralBackend::new(&settings).await.unwrap();
    println!("loaded in {:.1?}", start.elapsed());

    let mut session = backend.connect().await.ok().unwrap();
    let start = std::time::Instant::now();
    let chunk = crate::audio::CHUNK_SAMPLES * 2;
    let mut said = String::new();
    let mut slowest = Duration::ZERO;
    for part in pcm.chunks(chunk).filter(|part| part.len() == chunk) {
        let sent = std::time::Instant::now();
        session.send(part).await.unwrap();
        while session_queue_is_busy(&mut session, &mut said).await {}
        slowest = slowest.max(sent.elapsed());
    }
    let stop = std::time::Instant::now();
    assert!(session.finish().await.unwrap());
    loop {
        match session.recv_event().await {
            Ok(PipelineEvent::Transcript(data)) => said.push_str(&data.text),
            Ok(PipelineEvent::Disconnected) => break,
            Ok(_) => {}
            Err(e) => panic!("{e}"),
        }
    }
    println!(
        "{:.0} s of speech in {:.1?}, slowest chunk {slowest:.0?}, stop took {:.0?}\n{said}",
        pcm.len() as f32 / 32000.0,
        start.elapsed(),
        stop.elapsed()
    );
    assert!(!said.is_empty());
}

/// Picks up text until none comes for a moment, which keeps the test from
/// feeding faster than the model runs and being told that it is too slow.
async fn session_queue_is_busy(session: &mut Box<dyn SttSession>, said: &mut String) -> bool {
    match tokio::time::timeout(Duration::from_millis(45), session.recv_event()).await {
        Ok(Ok(PipelineEvent::Transcript(data))) => {
            said.push_str(&data.text);
            false
        }
        Ok(Ok(PipelineEvent::Warning(message))) => panic!("{message}"),
        Ok(Ok(_)) => true,
        Ok(Err(e)) => panic!("{e}"),
        Err(_) => false,
    }
}

#[test]
fn a_load_waits_for_the_cancelled_one_and_its_memory() {
    struct Loaded(Arc<AtomicBool>);
    impl Drop for Loaded {
        fn drop(&mut self) {
            std::thread::sleep(Duration::from_millis(50));
            self.0.store(true, Ordering::Relaxed);
        }
    }

    let freed = Arc::new(AtomicBool::new(false));
    let first_freed = Arc::clone(&freed);
    let cancelled = Arc::new(AtomicBool::new(false));
    let first_cancelled = Arc::clone(&cancelled);
    let (started, has_started) = std::sync::mpsc::channel();
    let first = std::thread::spawn(move || {
        load_exclusively(&first_cancelled, || {
            started.send(()).unwrap();
            std::thread::sleep(Duration::from_millis(50));
            Ok(Loaded(first_freed))
        })
        .is_err()
    });
    has_started.recv().unwrap();
    drop(CancelOnDrop(cancelled));

    let freed_before =
        load_exclusively(
            &AtomicBool::new(false),
            || Ok(freed.load(Ordering::Relaxed)),
        );

    assert_eq!(freed_before, Ok(true));
    assert!(first.join().unwrap());
}

#[test]
fn a_load_cancelled_while_waiting_never_begins() {
    let result = load_exclusively(&AtomicBool::new(true), || -> Result<(), String> {
        panic!("nobody needs it")
    });

    assert_eq!(result, Err(CANCELLED.to_owned()));
}
