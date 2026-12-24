use super::processes::{Process, Processes};
use super::{CHANNELS, SAMPLE_RATE, title};
use crate::audio::feeder::Feeder;
use crate::event::PipelineEvent;
use std::collections::BTreeSet;
use std::sync::OnceLock;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::Sender;
use wasapi::{
    AudioClient, Device, DeviceEnumerator, Direction, SampleType, SessionState, StreamMode,
    WasapiError, WaveFormat,
};
use windows_sys::Wdk::System::SystemServices::RtlGetVersion;
use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::SystemInformation::OSVERSIONINFOW;

/// Documented for 20348, but Windows 10 has it since version 2004.
const FIRST_BUILD: u32 = 19041;

/// How often to look whether the application has started or ended. What it says
/// before it is noticed is lost.
const CHECK_PERIOD: Duration = Duration::from_secs(1);
const RETRY_DELAY: Duration = Duration::from_secs(10);
/// How long one wait for sound may take, and with it stopping the capture.
const WAIT_MS: u32 = 200;

pub fn is_supported() -> bool {
    static SUPPORTED: OnceLock<bool> = OnceLock::new();
    *SUPPORTED.get_or_init(|| {
        let mut version = OSVERSIONINFOW {
            dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
            ..Default::default()
        };
        unsafe { RtlGetVersion(&mut version) };
        version.dwBuildNumber >= FIRST_BUILD
    })
}

/// Applications that play something or are ready to, by name.
pub fn playing() -> Vec<String> {
    if !is_supported() {
        return Vec::new();
    }
    // On a thread of its own: the window's has COM set up in a way of its own.
    let names = std::thread::spawn(|| {
        let _ = wasapi::initialize_mta();
        let processes = processes();
        let names: BTreeSet<_> = players()
            .into_iter()
            .filter(|&id| id != std::process::id())
            .filter_map(|id| processes.application(id))
            .map(str::to_owned)
            .collect();
        names
    });
    let mut names: Vec<_> = names.join().unwrap_or_default().into_iter().collect();
    names.sort_by_key(|name| name.to_lowercase());
    names
}

/// Listens to one application for as long as it exists. While the application
/// is not running it waits, and to the mixer that is just silence: a call that
/// has not begun is no reason to restart anything.
pub struct AppCapture {
    /// A message starts the capture, dropping this ends it.
    control: std::sync::mpsc::Sender<()>,
}

impl AppCapture {
    pub fn open(name: String, feeder: Feeder, tx_event: Sender<PipelineEvent>) -> Self {
        let (control, commands) = channel();
        std::thread::spawn(move || {
            if commands.recv().is_ok() {
                let _ = wasapi::initialize_mta();
                run(&name, feeder, &tx_event, &commands);
            }
        });
        Self { control }
    }

    pub fn play(&self) {
        let _ = self.control.send(());
    }
}

fn run(name: &str, mut feeder: Feeder, tx_event: &Sender<PipelineEvent>, commands: &Receiver<()>) {
    let mut warned = false;
    loop {
        let mut delay = CHECK_PERIOD;
        if let Some(id) = find(name) {
            tracing::info!("Listening to {name}, process {id}");
            match listen(id, name, &mut feeder, commands) {
                Ok(()) => tracing::info!("{name} is no longer listened to"),
                Err(e) => {
                    tracing::warn!("Cannot listen to {name}: {e}");
                    delay = RETRY_DELAY;
                    // Once is enough: it may go on failing for hours.
                    if !warned {
                        warned = true;
                        let text = format!("Cannot listen to {}", title(name));
                        let _ = tx_event.try_send(PipelineEvent::Warning(text));
                    }
                }
            }
        }
        if is_stopped(commands, delay) {
            return;
        }
    }
}

fn find(name: &str) -> Option<u32> {
    let processes = processes();
    // Asking who plays takes longer, and most of the time there is no one to ask about.
    processes.root(name, &[])?;
    processes.root(name, &players())
}

fn is_stopped(commands: &Receiver<()>, wait: Duration) -> bool {
    commands.recv_timeout(wait) == Err(RecvTimeoutError::Disconnected)
}

/// Returns once the process has ended or the capture is stopped.
fn listen(
    id: u32,
    name: &str,
    feeder: &mut Feeder,
    commands: &Receiver<()>,
) -> Result<(), WasapiError> {
    let format = WaveFormat::new(
        32,
        32,
        SampleType::Float,
        SAMPLE_RATE as usize,
        CHANNELS as usize,
        None,
    );
    let mode = StreamMode::EventsShared {
        autoconvert: true,
        buffer_duration_hns: 0,
    };
    let mut client = AudioClient::new_application_loopback_client(id, true)?;
    client.initialize_client(&format, Direction::Capture, mode, None)?;
    let ready = client.set_get_eventhandle()?;
    let capture = client.get_audiocaptureclient()?;
    client.start_stream()?;

    let mut samples: Vec<f32> = Vec::new();
    let mut next_check = Instant::now() + CHECK_PERIOD;
    while !is_stopped(commands, Duration::ZERO) {
        // Nothing to read is not an error, the application may be silent.
        let _ = ready.wait_for_event(WAIT_MS);
        while let Some(frames @ 1..) = capture.get_next_packet_size()? {
            let len = frames as usize * CHANNELS as usize;
            if samples.len() < len {
                samples.resize(len, 0.0);
            }
            let (read, _) = capture.read_from_device(bytemuck::cast_slice_mut(&mut samples))?;
            feeder.feed(&samples[..read as usize * CHANNELS as usize]);
        }
        if Instant::now() >= next_check {
            if !processes().is_running(id, name) {
                break;
            }
            next_check = Instant::now() + CHECK_PERIOD;
        }
    }
    client.stop_stream()
}

/// Processes known to the volume mixer, on any output device.
fn players() -> Vec<u32> {
    let devices = DeviceEnumerator::new()
        .and_then(|devices| devices.get_device_collection(Direction::Render));
    let devices = match devices {
        Ok(devices) => devices,
        Err(e) => {
            tracing::warn!("Failed to list applications that play sound: {e}");
            return Vec::new();
        }
    };
    let mut ids = Vec::new();
    for device in devices.into_iter().flatten() {
        // One that has just been unplugged must not hide the others.
        if let Err(e) = add_players(&device, &mut ids) {
            tracing::debug!("Failed to list what plays on a device: {e}");
        }
    }
    // The system's own sounds.
    ids.retain(|&id| id != 0);
    ids
}

fn add_players(device: &Device, ids: &mut Vec<u32>) -> Result<(), WasapiError> {
    let sessions = device
        .get_iaudiosessionmanager()?
        .get_audiosessionenumerator()?;
    for index in 0..sessions.get_count()? {
        let session = sessions.get_session(index)?;
        if !matches!(session.get_state(), Ok(SessionState::Expired)) {
            ids.extend(session.get_process_id());
        }
    }
    Ok(())
}

fn processes() -> Processes {
    let mut list = Vec::new();
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return Processes::new(list);
        }
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = Process32FirstW(snapshot, &mut entry);
        while found != 0 {
            let name = &entry.szExeFile;
            let len = name.iter().position(|&c| c == 0).unwrap_or(name.len());
            list.push(Process {
                id: entry.th32ProcessID,
                parent: entry.th32ParentProcessID,
                name: String::from_utf16_lossy(&name[..len]),
            });
            found = Process32NextW(snapshot, &mut entry);
        }
        CloseHandle(snapshot);
    }
    Processes::new(list)
}
