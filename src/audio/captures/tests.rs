use super::*;
use crate::audio::device::DeviceKind;
use std::sync::Mutex;
use tokio::sync::mpsc::{Receiver, channel};

#[derive(Default)]
struct World {
    /// Whether the device is plugged in.
    plugged: AtomicBool,
    /// When it was tried.
    tries: Mutex<Vec<Instant>>,
}

struct FakeDevices(Arc<World>);

/// Says when the capture has been let go.
struct FakeSession(Arc<AtomicBool>);

impl Drop for FakeSession {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

impl Devices for FakeDevices {
    type Session = FakeSession;

    fn open(&self, _source: &AudioSource) -> Result<(FakeSession, MixerInput), OmniSttErrors> {
        self.0.tries.lock().unwrap().push(Instant::now());
        if !self.0.plugged.load(Ordering::Relaxed) {
            return Err(OmniSttErrors::NotFoundAudioDevice);
        }
        let input = MixerInput {
            rx: channel(1).1,
            tx_recycle: channel(1).0,
            lost: Arc::default(),
        };
        Ok((FakeSession(Arc::default()), input))
    }

    fn present(&self, sources: &[AudioSource]) -> Option<Vec<bool>> {
        Some(vec![self.0.plugged.load(Ordering::Relaxed); sources.len()])
    }
}

fn source() -> AudioSource {
    AudioSource {
        kind: DeviceKind::Input,
        id: crate::audio::device::SettingDeviceId::Foreign("test".into()),
    }
}

fn captures(plugged: bool) -> (Arc<World>, Captures<FakeDevices>, Receiver<MixerInput>) {
    let world = Arc::new(World::default());
    world.plugged.store(plugged, Ordering::Relaxed);
    let (tx_inputs, rx_inputs) = channel(4);
    let captures = Captures::new(FakeDevices(Arc::clone(&world)), tx_inputs);
    (world, captures, rx_inputs)
}

async fn within(seconds: u64, inputs: &mut Receiver<MixerInput>) -> Option<MixerInput> {
    tokio::time::timeout(Duration::from_secs(seconds), inputs.recv())
        .await
        .ok()
        .flatten()
}

#[tokio::test(start_paused = true)]
async fn a_lost_capture_is_released_and_opened_again() {
    let (_world, mut captures, mut inputs) = captures(true);
    let released = Arc::new(AtomicBool::new(false));
    let lost = Arc::new(AtomicBool::new(false));
    captures.add_running(
        source(),
        FakeSession(Arc::clone(&released)),
        Arc::clone(&lost),
    );
    tokio::spawn(captures.run());

    assert!(within(60, &mut inputs).await.is_none(), "nothing was lost");
    lost.store(true, Ordering::Relaxed);

    assert!(within(3, &mut inputs).await.is_some());
    assert!(released.load(Ordering::Relaxed));
}

#[tokio::test(start_paused = true)]
async fn a_source_missing_at_the_start_joins_once_plugged_in() {
    let (world, mut captures, mut inputs) = captures(false);
    captures.add_missing(source());
    tokio::spawn(captures.run());

    assert!(within(120, &mut inputs).await.is_none());
    world.plugged.store(true, Ordering::Relaxed);

    assert!(within(20, &mut inputs).await.is_some());
}

#[tokio::test(start_paused = true)]
async fn an_absent_source_is_tried_ever_more_slowly() {
    let (world, mut captures, mut inputs) = captures(false);
    captures.add_missing(source());
    tokio::spawn(captures.run());
    assert!(within(120, &mut inputs).await.is_none());

    let tries = world.tries.lock().unwrap();
    let last_gap = tries[tries.len() - 1] - tries[tries.len() - 2];
    assert!(tries[1] - tries[0] <= Duration::from_secs(3));
    assert!(last_gap >= Duration::from_secs(15));
}

#[tokio::test(start_paused = true)]
async fn a_device_that_vanishes_without_an_error_counts_as_lost() {
    let (world, mut captures, mut inputs) = captures(true);
    let lost = Arc::new(AtomicBool::new(false));
    captures.add_running(source(), FakeSession(Arc::default()), Arc::clone(&lost));
    tokio::spawn(captures.run());

    world.plugged.store(false, Ordering::Relaxed);
    assert!(within(20, &mut inputs).await.is_none());
    assert!(lost.load(Ordering::Relaxed), "the loss went unnoticed");

    world.plugged.store(true, Ordering::Relaxed);
    assert!(within(20, &mut inputs).await.is_some());
}

#[tokio::test(start_paused = true)]
async fn stopping_releases_every_capture() {
    let (_world, mut captures, _inputs) = captures(true);
    let released = Arc::new(AtomicBool::new(false));
    captures.add_running(source(), FakeSession(Arc::clone(&released)), Arc::default());
    let task = tokio::spawn(captures.run());
    tokio::time::sleep(Duration::from_secs(1)).await;

    task.abort();
    let _ = task.await;

    assert!(released.load(Ordering::Relaxed));
}
