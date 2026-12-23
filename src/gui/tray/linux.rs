use std::sync::mpsc::Sender;

use eframe::egui::{Context, IconData};
use ksni::menu::StandardItem;
use ksni::{Icon, MenuItem, ToolTip, Tray, TrayMethods};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

use super::{TrayAction, TrayStatus};
use crate::errors::OmniSttErrors;
use crate::{APP_ID, TOOLTIP};

struct LinuxTray {
    icon: Vec<Icon>,
    status: TrayStatus,
    ctx: Context,
    tx: Sender<Result<TrayAction, OmniSttErrors>>,
}

impl LinuxTray {
    fn emit(&self, action: TrayAction) {
        if self.tx.send(Ok(action)).is_ok() {
            self.ctx.request_repaint();
        }
    }
}

impl Tray for LinuxTray {
    fn id(&self) -> String {
        APP_ID.to_owned()
    }

    fn title(&self) -> String {
        TOOLTIP.to_owned()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        self.icon.clone()
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            title: self.status.tooltip().to_owned(),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.emit(TrayAction::OpenSettings);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        vec![
            StandardItem {
                label: "Open Settings".into(),
                activate: Box::new(|tray: &mut Self| tray.emit(TrayAction::OpenSettings)),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: self.status.start_label().into(),
                activate: Box::new(|tray: &mut Self| tray.emit(TrayAction::Start)),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Quit".into(),
                activate: Box::new(|tray: &mut Self| tray.emit(TrayAction::Quit)),
                ..Default::default()
            }
            .into(),
        ]
    }
}

pub fn spawn(
    icon: IconData,
    ctx: Context,
    tx: Sender<Result<TrayAction, OmniSttErrors>>,
) -> UnboundedSender<TrayStatus> {
    let (status_tx, mut status_rx) = unbounded_channel::<TrayStatus>();

    tokio::spawn(async move {
        let tray = LinuxTray {
            icon: rgba_to_argb_icon(icon),
            status: TrayStatus::Settings,
            ctx: ctx.clone(),
            tx: tx.clone(),
        };

        let handle = match tray.spawn().await {
            Ok(handle) => handle,
            Err(err) => {
                let _ = tx.send(Err(OmniSttErrors::Tray(err.to_string())));
                ctx.request_repaint();
                return;
            }
        };

        while let Some(status) = status_rx.recv().await {
            handle
                .update(move |tray: &mut LinuxTray| {
                    tray.status = status;
                })
                .await;
        }

        handle.shutdown().await;
    });

    status_tx
}

/// Converts RGBA pixels into the ARGB32 (network byte order) format expected by
/// the freedesktop StatusNotifierItem specification.
fn rgba_to_argb_icon(icon: IconData) -> Vec<Icon> {
    let expected_len = (icon.width as usize)
        .saturating_mul(icon.height as usize)
        .saturating_mul(4);
    if icon.width == 0 || icon.height == 0 || icon.rgba.len() != expected_len {
        return Vec::new();
    }

    let mut data = Vec::with_capacity(icon.rgba.len());
    for px in icon.rgba.chunks_exact(4) {
        data.push(px[3]);
        data.push(px[0]);
        data.push(px[1]);
        data.push(px[2]);
    }

    vec![Icon {
        width: icon.width as i32,
        height: icon.height as i32,
        data,
    }]
}
