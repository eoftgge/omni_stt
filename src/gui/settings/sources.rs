use super::widgets::{label, row, section, settings_grid};
use crate::audio::device::{AudioSource, DeviceKind, MappableAvailableDevices, SettingDeviceId};
use crate::audio::{CHUNK_PERIOD, apps};
use crate::settings::audio::SettingsAudio;
use eframe::egui;
use eframe::egui::{Checkbox, Color32, RichText, Slider, Ui};

pub(super) fn ui_section_sources(
    ui: &mut Ui,
    settings_audio: &mut SettingsAudio,
    devices: &mut MappableAvailableDevices,
) {
    section(ui, None, |ui| {
        settings_grid("audio_grid").show(ui, |ui| {
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                label(ui, "Sources:");
            });
            ui.vertical(|ui| {
                ui_group(ui, "System default");
                for kind in DeviceKind::DEVICES {
                    ui_source(
                        ui,
                        settings_audio,
                        AudioSource::default_of(kind),
                        kind.label(),
                    )
                    .on_hover_text("Follows the device chosen in the system settings");
                }
                // Before the devices: a computer can have a dozen devices, and below them
                // nobody would find it.
                if apps::is_supported() {
                    ui_apps(ui, settings_audio, devices);
                }
                for kind in DeviceKind::DEVICES {
                    ui_group(ui, kind.label());
                    for device in devices.iter(kind) {
                        let source = AudioSource {
                            kind,
                            id: device.id().clone(),
                        };
                        ui_source(ui, settings_audio, source, device.name());
                    }
                }

                if ui.button("Rescan").clicked() {
                    devices.refresh();
                }
            });
            ui.end_row();

            // Stored as a chunk count; people think in seconds.
            let chunk = CHUNK_PERIOD.as_secs_f64();
            row(
                ui,
                "Keep listening:",
                Slider::new(&mut settings_audio.hangover_chunks, 0..=50)
                    .custom_formatter(move |n, _| format!("{:.1} s", n * chunk)),
            )
            .on_hover_text(
                "How long audio keeps flowing after speech stops, so the end of a \
                 phrase is not cut off",
            );
            row(
                ui,
                "Noise gate:",
                Slider::new(&mut settings_audio.vad_threshold, 0..=2000).logarithmic(true),
            )
            .on_hover_text(
                "Sound quieter than this counts as silence and is not recognised. \
                 Raise it if background noise turns into stray words, lower it if \
                 quiet speech is missed.",
            );
        });
    });
}

fn ui_group(ui: &mut Ui, name: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(name).small().weak());
}

fn ui_source(
    ui: &mut Ui,
    settings: &mut SettingsAudio,
    source: AudioSource,
    name: &str,
) -> egui::Response {
    let mut checked = settings.is_ticked(&source);
    let response = ui.add(Checkbox::new(&mut checked, name));
    if response.changed() {
        settings.toggle(source);
    }
    response
}

fn ui_apps(ui: &mut Ui, settings: &mut SettingsAudio, devices: &mut MappableAvailableDevices) {
    ui_group(ui, DeviceKind::Application.label());

    // The ones ticked before may not be running now.
    let mut names = devices.apps().to_vec();
    for source in &settings.sources {
        if let SettingDeviceId::App(name) = &source.id
            && !names.contains(name)
        {
            names.push(name.clone());
        }
    }
    if names.is_empty() {
        ui.label(
            RichText::new("None plays sound right now. Start one and press Rescan.")
                .small()
                .weak(),
        );
    }
    for name in &names {
        ui_source(
            ui,
            settings,
            AudioSource::application(name),
            apps::title(name),
        )
        .on_hover_text("Only this application. If it is closed, waits for it to start.");
    }

    let is_ticked = |kind| {
        settings
            .sources
            .iter()
            .any(|s| s.kind == kind && s.is_native())
    };
    if is_ticked(DeviceKind::Application) && is_ticked(DeviceKind::Output) {
        ui.add(
            egui::Label::new(
                RichText::new(
                    "⚠ System audio usually includes the applications too. \
                     Untick it to hear only them.",
                )
                .small()
                .color(Color32::from_rgb(220, 160, 60)),
            )
            .wrap(),
        );
    }
}
