#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "windows")]
pub mod pump;

#[cfg(not(target_os = "linux"))]
use std::sync::mpsc::Sender;
use std::sync::mpsc::{Receiver, channel};
#[cfg(target_os = "windows")]
use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};

use eframe::egui::{Context, IconData};
#[cfg(target_os = "linux")]
use tokio::sync::mpsc::UnboundedSender;
#[cfg(not(target_os = "linux"))]
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem};
#[cfg(not(target_os = "linux"))]
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

use crate::TOOLTIP;
use crate::errors::OmniSttErrors;

#[derive(Clone, Copy, Debug)]
pub enum TrayAction {
    OpenSettings,
    /// Starts the overlay from the settings, or restarts a running one. The
    /// menu item reads "Start" or "Restart" to match.
    Start,
    Quit,
}

/// What the tray says about the subtitles. With the overlay up it is the only
/// place that does, the screen itself is kept clear.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayStatus {
    Settings,
    Running,
    NoAudio,
    Stopped,
}

impl TrayStatus {
    #[cfg(target_os = "windows")]
    const ALL: [Self; 4] = [Self::Settings, Self::Running, Self::NoAudio, Self::Stopped];

    fn start_label(self) -> &'static str {
        match self {
            Self::Settings => "Start",
            Self::Running | Self::NoAudio | Self::Stopped => "Restart",
        }
    }

    fn tooltip(self) -> &'static str {
        match self {
            Self::Settings | Self::Running => TOOLTIP,
            Self::NoAudio => "Omni-STT: waiting for an audio device",
            Self::Stopped => "Omni-STT: subtitles are off",
        }
    }
}

#[cfg(not(target_os = "linux"))]
struct Tray {
    icon: TrayIcon,
    ids: [(MenuId, TrayAction); 3],
    start: MenuItem,
}

pub struct AppTray {
    events: Receiver<Result<TrayAction, OmniSttErrors>>,
    /// The tray thread's id once its menu exists, 0 before.
    #[cfg(target_os = "windows")]
    tray_thread: Arc<AtomicU32>,
    #[cfg(target_os = "linux")]
    status_tx: UnboundedSender<TrayStatus>,
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    icon: Option<TrayIcon>,
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    start_item: Option<MenuItem>,
    /// What the tray currently says, so it is only touched on a change.
    status: TrayStatus,
    tray_failed: bool,
}

impl AppTray {
    #[cfg(target_os = "windows")]
    pub fn spawn(icon: IconData, ctx: Context) -> Self {
        let (tx, events) = channel();
        let tray_thread = Arc::new(AtomicU32::new(0));
        let thread_slot = Arc::clone(&tray_thread);
        std::thread::spawn(move || tray_main(icon, ctx, tx, thread_slot));
        Self {
            events,
            tray_thread,
            status: TrayStatus::Settings,
            tray_failed: false,
        }
    }

    #[cfg(target_os = "linux")]
    pub fn spawn(icon: IconData, ctx: Context) -> Self {
        let (tx, events) = channel();
        let status_tx = linux::spawn(icon, ctx, tx);
        Self {
            events,
            status_tx,
            status: TrayStatus::Settings,
            tray_failed: false,
        }
    }

    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    pub fn spawn(icon: IconData, ctx: Context) -> Self {
        let (tx, events) = channel();

        let (icon, start_item) = match build_tray(icon) {
            Ok(Tray { icon, ids, start }) => {
                std::thread::spawn(move || forward_menu_events(ids, ctx, tx));
                (Some(icon), Some(start))
            }
            Err(e) => {
                let _ = tx.send(Err(e));
                (None, None)
            }
        };

        Self {
            events,
            icon,
            start_item,
            status: TrayStatus::Settings,
            tray_failed: false,
        }
    }

    pub fn poll(&self) -> Option<Result<TrayAction, OmniSttErrors>> {
        self.events.try_recv().ok()
    }

    pub fn set_status(&mut self, status: TrayStatus) {
        if self.status == status {
            return;
        }

        #[cfg(target_os = "windows")]
        {
            let thread = self.tray_thread.load(Ordering::Acquire);
            if thread == 0 || !pump::post_status(thread, status) {
                return;
            }
        }
        #[cfg(target_os = "linux")]
        {
            let _ = self.status_tx.send(status);
        }
        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
        {
            if let Some(item) = &self.start_item {
                item.set_text(status.start_label());
            }
            if let Some(icon) = &self.icon {
                let _ = icon.set_tooltip(Some(status.tooltip()));
            }
        }

        self.status = status;
    }

    pub fn set_failed(&mut self) {
        self.tray_failed = true;
    }

    pub fn is_failed(&self) -> bool {
        self.tray_failed
    }
}

#[cfg(target_os = "windows")]
fn tray_main(
    icon: IconData,
    ctx: Context,
    tx: Sender<Result<TrayAction, OmniSttErrors>>,
    thread_slot: Arc<AtomicU32>,
) {
    let Tray { icon, ids, start } = match build_tray(icon) {
        Ok(tray) => tray,
        Err(err) => {
            let _ = tx.send(Err(err));
            ctx.request_repaint();
            return;
        }
    };

    thread_slot.store(pump::current_thread(), Ordering::Release);
    std::thread::spawn(move || forward_menu_events(ids, ctx, tx));
    pump::run(|status| {
        start.set_text(status.start_label());
        let _ = icon.set_tooltip(Some(status.tooltip()));
    });
}

#[cfg(not(target_os = "linux"))]
fn build_tray(icon: IconData) -> Result<Tray, OmniSttErrors> {
    let image = Icon::from_rgba(icon.rgba, icon.width, icon.height)?;

    let open_settings = MenuItem::new("Open Settings", true, None);
    let start = MenuItem::new(TrayStatus::Settings.start_label(), true, None);
    let quit = MenuItem::new("Quit", true, None);

    let ids = [
        (open_settings.id().clone(), TrayAction::OpenSettings),
        (start.id().clone(), TrayAction::Start),
        (quit.id().clone(), TrayAction::Quit),
    ];

    let menu = Menu::new();
    menu.append(&open_settings)?;
    menu.append(&start)?;
    menu.append(&quit)?;

    let icon = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip(TOOLTIP)
        .with_icon(image)
        .build()?;

    Ok(Tray { icon, ids, start })
}

#[cfg(not(target_os = "linux"))]
fn forward_menu_events(
    ids: [(MenuId, TrayAction); 3],
    ctx: Context,
    tx: Sender<Result<TrayAction, OmniSttErrors>>,
) {
    while let Ok(event) = MenuEvent::receiver().recv() {
        let Some((_, action)) = ids.iter().find(|(id, _)| *id == event.id) else {
            continue;
        };

        if tx.send(Ok(*action)).is_err() {
            break;
        }
        ctx.request_repaint();
    }
}
