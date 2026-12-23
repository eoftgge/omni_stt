use super::*;
use std::time::Duration;
use tokio::sync::mpsc::channel;
use tokio::time::timeout;

struct Capture {
    _tx: Sender<AudioSample>,
    lost: Arc<AtomicBool>,
}

/// A capture whose channel stays open the way WASAPI leaves it.
fn capture() -> (Capture, MixerInput) {
    let (tx, rx) = channel(4);
    let (tx_recycle, _) = channel(4);
    let lost = Arc::new(AtomicBool::new(false));
    let input = MixerInput {
        rx,
        tx_recycle,
        lost: Arc::clone(&lost),
    };
    (Capture { _tx: tx, lost }, input)
}

fn start(inputs: Vec<MixerInput>) -> Receiver<AudioSample> {
    let (_, rx_recycle) = channel(4);
    let (tx_mixed, rx_mixed) = channel(64);
    tokio::spawn(AudioMixer::new(inputs, rx_recycle, tx_mixed).run());
    rx_mixed
}

#[tokio::test(start_paused = true)]
async fn a_lost_capture_ends_the_mixer_though_its_channel_is_open() {
    let (capture, input) = capture();
    let mut mixed = start(vec![input]);
    assert!(mixed.recv().await.is_some());

    capture.lost.store(true, Ordering::Relaxed);

    let ended = timeout(Duration::from_secs(5), async {
        while mixed.recv().await.is_some() {}
    });
    assert!(ended.await.is_ok(), "the mixer kept ticking");
}

#[tokio::test(start_paused = true)]
async fn losing_one_capture_leaves_the_others_running() {
    let (first, first_input) = capture();
    let (_second, second_input) = capture();
    let mut mixed = start(vec![first_input, second_input]);

    first.lost.store(true, Ordering::Relaxed);

    for _ in 0..20 {
        assert!(mixed.recv().await.is_some());
    }
}
