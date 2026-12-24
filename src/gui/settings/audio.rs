use super::layout::{label, row, section, settings_grid};
use crate::audio::device::{AudioSource, DeviceKind, MappableAvailableDevices, SettingDeviceId};
use crate::audio::{CHUNK_PERIOD, apps};
use crate::settings::audio::SettingsAudio;
use eframe::egui;
use eframe::egui::{Checkbox, Color32, RichText, Slider, Ui};

pub(super) fn ui_section_audio(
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
                let sources = &mut settings_audio.sources;
                // First: a computer can have a dozen devices, and below them
                // nobody would find it.
                if apps::is_supported() {
                    ui_apps(ui, sources, devices);
                }
                for kind in DeviceKind::DEVICES {
                    ui.add_space(4.0);
                    ui.label(RichText::new(kind.label()).small().weak());

                    for device in devices.iter(kind) {
                        let source = AudioSource {
                            kind,
                            id: device.id().clone(),
                        };
                        ui_source(ui, sources, source, device.name());
                    }
                }

                if !settings_audio.sources.iter().any(AudioSource::is_native) {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("Nothing ticked — system audio will be used")
                            .small()
                            .weak(),
                    );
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

fn ui_source(
    ui: &mut Ui,
    sources: &mut Vec<AudioSource>,
    source: AudioSource,
    name: &str,
) -> egui::Response {
    let mut checked = sources.contains(&source);
    let response = ui.add(Checkbox::new(&mut checked, name));
    if response.changed() {
        if checked {
            sources.push(source);
        } else {
            sources.retain(|saved| saved != &source);
        }
    }
    response
}

fn ui_apps(ui: &mut Ui, sources: &mut Vec<AudioSource>, devices: &mut MappableAvailableDevices) {
    ui.add_space(4.0);
    ui.label(
        RichText::new(DeviceKind::Application.label())
            .small()
            .weak(),
    );

    // The ones ticked before may not be running now.
    let mut names = devices.apps().to_vec();
    for source in sources.iter() {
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
            sources,
            AudioSource::application(name),
            apps::title(name),
        )
        .on_hover_text("Only this application. If it is closed, waits for it to start.");
    }

    let is_ticked = |kind| sources.iter().any(|s| s.kind == kind && s.is_native());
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
