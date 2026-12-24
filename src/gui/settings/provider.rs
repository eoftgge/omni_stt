use super::layout::{label, row, section, settings_grid};
use crate::settings::KeyStorage;
use crate::settings::languages::LanguageHint;
use crate::settings::provider::{
    ProviderType, SettingsProvider, SonioxSettings, VoskSettings, VoxtralDelay, VoxtralSettings,
};
use crate::stt::adapters::probe::{LibraryProbe, ProbeStatus};
use eframe::egui::{self, Checkbox, Color32, ComboBox, Context, RichText, TextEdit, Ui};
use std::fmt::Debug;
use std::path::{Path, PathBuf};
use tokio::sync::oneshot;

#[derive(Clone, Copy)]
enum PickTarget {
    VoskModel,
    VoskLibrary,
    VoxtralModel,
    VoxtralLibrary,
}

#[derive(Default)]
pub struct FilePicker {
    pending: Option<(PickTarget, oneshot::Receiver<Option<PathBuf>>)>,
}

impl FilePicker {
    fn start(&mut self, target: PickTarget, ctx: Context) {
        if self.pending.is_some() {
            return;
        }
        let (tx, rx) = oneshot::channel();
        tokio::spawn(async move {
            let handle = match target {
                PickTarget::VoskModel => rfd::AsyncFileDialog::new().pick_folder().await,
                PickTarget::VoskLibrary | PickTarget::VoxtralLibrary => {
                    rfd::AsyncFileDialog::new().pick_file().await
                }
                PickTarget::VoxtralModel => {
                    rfd::AsyncFileDialog::new()
                        .add_filter("Voxtral model", &["gguf"])
                        .pick_file()
                        .await
                }
            };
            let _ = tx.send(handle.map(|h| h.path().to_path_buf()));
            ctx.request_repaint();
        });
        self.pending = Some((target, rx));
    }

    fn poll(&mut self, provider: &mut SettingsProvider) {
        let Some((target, rx)) = &mut self.pending else {
            return;
        };
        match rx.try_recv() {
            Ok(Some(picked)) => {
                match target {
                    PickTarget::VoskModel => provider.vosk.model_path = picked,
                    PickTarget::VoskLibrary => provider.vosk.library_path = picked,
                    PickTarget::VoxtralModel => provider.voxtral.model_path = picked,
                    PickTarget::VoxtralLibrary => provider.voxtral.library_path = picked,
                }
                self.pending = None;
            }
            Ok(None) | Err(oneshot::error::TryRecvError::Closed) => {
                self.pending = None;
            }
            Err(oneshot::error::TryRecvError::Empty) => {}
        }
    }

    fn is_busy(&self) -> bool {
        self.pending.is_some()
    }
}

pub(super) fn ui_section_provider(
    ui: &mut Ui,
    settings_provider: &mut SettingsProvider,
    key_storage: &KeyStorage,
    vosk_probe: &mut LibraryProbe,
    voxtral_probe: &mut LibraryProbe,
    file_picker: &mut FilePicker,
) {
    file_picker.poll(settings_provider);
    section(ui, None, |ui| {
        ui.horizontal(|ui| {
            ui.selectable_value(
                &mut settings_provider.active_type,
                ProviderType::Soniox,
                "Soniox (Cloud)",
            );
            ui.selectable_value(
                &mut settings_provider.active_type,
                ProviderType::Vosk,
                "Vosk (Offline)",
            );
            ui.selectable_value(
                &mut settings_provider.active_type,
                ProviderType::Voxtral,
                "Voxtral (Offline, GPU)",
            );
        });

        ui.separator();

        match settings_provider.active_type {
            ProviderType::Soniox => {
                ui_soniox_settings(ui, &mut settings_provider.soniox, key_storage)
            }
            ProviderType::Vosk => {
                ui_vosk_settings(ui, &mut settings_provider.vosk, vosk_probe, file_picker)
            }
            ProviderType::Voxtral => ui_voxtral_settings(
                ui,
                &mut settings_provider.voxtral,
                voxtral_probe,
                file_picker,
            ),
        }
    });
}

fn ui_soniox_settings(ui: &mut Ui, soniox: &mut SonioxSettings, key_storage: &KeyStorage) {
    settings_grid("soniox_grid").show(ui, |ui| {
        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
            label(ui, "API Key:");
        });
        ui.vertical(|ui| {
            ui.add(TextEdit::singleline(&mut soniox.api_key.0).password(true));
            ui_key_storage(ui, &mut soniox.store_key_in_file, key_storage);
        });
        ui.end_row();

        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
            label(ui, "Languages:");
        });
        ui.vertical(|ui| {
            let mut to_remove = None;
            for (i, hint) in soniox.language_hints.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    label(ui, &format!("{}.", i + 1));
                    ui_language_searchable_combo(ui, format!("hint_{}", i), hint);
                    if ui.button("×").clicked() {
                        to_remove = Some(i);
                    }
                });
            }
            if let Some(i) = to_remove {
                soniox.language_hints.remove(i);
            }
            if ui.button("+ Add").clicked() {
                soniox.language_hints.push(LanguageHint::English);
            }
        });
        ui.end_row();

        label(ui, "Translation:");
        ui.add(Checkbox::new(&mut soniox.enable_translate, "Enable"));

        if soniox.enable_translate {
            ui.end_row();
            ui.add(egui::Label::new("Target language:").extend());
            ui_language_searchable_combo(ui, "target_lang", &mut soniox.target_language);
        }
        ui.end_row();

        row(
            ui,
            "Context:",
            TextEdit::multiline(&mut soniox.context)
                .desired_rows(2)
                .hint_text("Topic, names and terms to expect"),
        );
        row(
            ui,
            "Options:",
            Checkbox::new(&mut soniox.enable_speakers, "Label speakers"),
        );
    });
}

fn ui_vosk_settings(
    ui: &mut Ui,
    vosk: &mut VoskSettings,
    probe: &mut LibraryProbe,
    file_picker: &mut FilePicker,
) {
    let busy = file_picker.is_busy();

    settings_grid("vosk_grid").show(ui, |ui| {
        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
            label(ui, "Model:");
        });
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                let mut path = vosk.model_path.display().to_string();
                if ui
                    .add(TextEdit::singleline(&mut path).desired_width(200.0))
                    .changed()
                {
                    vosk.model_path = PathBuf::from(path);
                }
                if ui
                    .add_enabled(!busy, egui::Button::new("📂"))
                    .on_hover_text("Pick the model folder")
                    .clicked()
                {
                    file_picker.start(PickTarget::VoskModel, ui.ctx().clone());
                }
            });
            ui_model_hint(ui, &vosk.model_path);
        });
        ui.end_row();

        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
            label(ui, "Library:");
        });
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                let mut path = vosk.library_path.display().to_string();
                if ui
                    .add(
                        TextEdit::singleline(&mut path)
                            .desired_width(200.0)
                            .hint_text("auto"),
                    )
                    .changed()
                {
                    vosk.library_path = PathBuf::from(path);
                }
                if ui
                    .add_enabled(!busy, egui::Button::new("📂"))
                    .on_hover_text("Pick libvosk")
                    .clicked()
                {
                    file_picker.start(PickTarget::VoskLibrary, ui.ctx().clone());
                }
            });
            let ctx = ui.ctx().clone();
            ui_library_hint(
                ui,
                probe.check(&vosk.library_path, move || ctx.request_repaint()),
            );
        });
        ui.end_row();
    });
}

fn ui_voxtral_settings(
    ui: &mut Ui,
    voxtral: &mut VoxtralSettings,
    probe: &mut LibraryProbe,
    file_picker: &mut FilePicker,
) {
    settings_grid("voxtral_grid").show(ui, |ui| {
        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
            label(ui, "Model:");
        });
        ui.vertical(|ui| {
            ui_path(
                ui,
                &mut voxtral.model_path,
                "",
                "Pick the model file",
                PickTarget::VoxtralModel,
                file_picker,
            );
            ui_voxtral_model_hint(ui, &voxtral.model_path);
        });
        ui.end_row();

        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
            label(ui, "Library:");
        });
        ui.vertical(|ui| {
            ui_path(
                ui,
                &mut voxtral.library_path,
                "auto",
                "Pick the transcribe library",
                PickTarget::VoxtralLibrary,
                file_picker,
            );
            let ctx = ui.ctx().clone();
            let status = probe.check(&voxtral.library_path, move || ctx.request_repaint());
            ui_engine_hint(ui, status);
        });
        ui.end_row();

        label(ui, "Delay:");
        ComboBox::from_id_salt("voxtral_delay")
            .selected_text(voxtral.delay.to_string())
            .width(220.0)
            .show_ui(ui, |ui| {
                for delay in VoxtralDelay::ALL {
                    ui.selectable_value(&mut voxtral.delay, delay, delay.to_string());
                }
            });
        ui.end_row();
    });
}

fn ui_path(
    ui: &mut Ui,
    path: &mut PathBuf,
    hint: &str,
    tooltip: &str,
    target: PickTarget,
    file_picker: &mut FilePicker,
) {
    ui.horizontal(|ui| {
        let mut text = path.display().to_string();
        if ui
            .add(
                TextEdit::singleline(&mut text)
                    .desired_width(200.0)
                    .hint_text(hint),
            )
            .changed()
        {
            *path = PathBuf::from(text);
        }
        if ui
            .add_enabled(!file_picker.is_busy(), egui::Button::new("📂"))
            .on_hover_text(tooltip)
            .clicked()
        {
            file_picker.start(target, ui.ctx().clone());
        }
    });
}

fn ui_language_searchable_combo(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash + Debug,
    selected: &mut LanguageHint,
) {
    let id = ui.make_persistent_id(id_salt);
    let mut search_term = ui.data_mut(|d| d.get_temp::<String>(id).unwrap_or_default());

    ComboBox::from_id_salt(id)
        .selected_text(selected.to_string())
        .height(250.)
        .show_ui(ui, |ui| {
            ui.set_min_width(180.0);
            ui.set_min_height(250.0);
            let text_edit_response = ui.add(
                TextEdit::singleline(&mut search_term)
                    .hint_text("🔍 Search...")
                    .desired_width(f32::INFINITY),
            );

            if !text_edit_response.has_focus() {
                text_edit_response.request_focus();
            }

            ui.separator();
            let query = search_term.to_lowercase();
            for lang in LanguageHint::all() {
                let lang_name = lang.to_string();
                if (query.is_empty() || lang_name.to_lowercase().contains(&query))
                    && ui.selectable_value(selected, *lang, lang_name).clicked()
                {
                    search_term.clear();
                }
            }
        });

    ui.data_mut(|d| d.insert_temp(id, search_term));
}

fn ui_key_storage(ui: &mut Ui, store_key_in_file: &mut bool, key_storage: &KeyStorage) {
    match key_storage {
        KeyStorage::Keyring => {
            ui.add(Checkbox::new(
                store_key_in_file,
                "Keep in omni.toml (portable)",
            ))
            .on_hover_text(
                "For a copy of the app carried between computers, e.g. on a USB stick. \
                 The system keychain belongs to one computer, so the key would not \
                 travel with the folder.",
            );

            if *store_key_in_file {
                ui.label(
                    RichText::new("⚠ Stored in omni.toml as plain text")
                        .small()
                        .color(Color32::from_rgb(220, 160, 60)),
                );
            } else {
                ui.label(
                    RichText::new("🔒 Stored in the system keychain")
                        .small()
                        .weak(),
                );
            }
        }
        KeyStorage::PlainFile { reason } => {
            ui.label(
                RichText::new(
                    "⚠ System keychain unavailable — the key is stored in omni.toml as plain text",
                )
                .small()
                .color(Color32::from_rgb(220, 160, 60)),
            )
            .on_hover_text(reason);
        }
    }
}

fn ui_model_hint(ui: &mut Ui, path: &Path) {
    if path.as_os_str().is_empty() {
        ui.label(
            RichText::new("Pick the folder of an unpacked Vosk model")
                .small()
                .weak(),
        );
    } else if path.join("am").is_dir() && path.join("conf").is_dir() {
        ui.label(RichText::new("✔ Looks like a Vosk model").small().weak());
    } else {
        ui.label(
            RichText::new("⚠ No am/ and conf/ inside — probably not a model folder")
                .small()
                .color(Color32::from_rgb(220, 160, 60)),
        );
    }
}

fn ui_library_hint(ui: &mut Ui, status: ProbeStatus<'_>) {
    match status {
        ProbeStatus::Checking => {
            ui.label(RichText::new("Checking libvosk...").small().weak());
        }
        ProbeStatus::Ready(Ok(())) => {
            ui.label(RichText::new("✔ libvosk found").small().weak());
        }
        ProbeStatus::Ready(Err(reason)) => {
            ui.label(
                RichText::new("⚠ libvosk not found")
                    .small()
                    .color(Color32::from_rgb(220, 160, 60)),
            )
            .on_hover_text(reason);
            ui.hyperlink_to(
                RichText::new("Get it from the Vosk releases").small(),
                "https://github.com/alphacep/vosk-api/releases",
            );
        }
    }
}

fn ui_voxtral_model_hint(ui: &mut Ui, path: &Path) {
    let gguf = path.extension().is_some_and(|ext| ext == "gguf");
    if gguf && path.is_file() {
        ui.label(RichText::new("✔ Model file found").small().weak());
        return;
    }
    if !path.as_os_str().is_empty() {
        ui.label(
            RichText::new("⚠ Not a .gguf file")
                .small()
                .color(Color32::from_rgb(220, 160, 60)),
        );
    }
    ui.hyperlink_to(
        RichText::new("Get a model, Q4_K_M is enough").small(),
        "https://huggingface.co/handy-computer/Voxtral-Mini-4B-Realtime-2602-gguf",
    );
}

fn ui_engine_hint(ui: &mut Ui, status: ProbeStatus<'_>) {
    match status {
        ProbeStatus::Checking => {
            ui.label(RichText::new("Checking transcribe.cpp...").small().weak());
        }
        ProbeStatus::Ready(Ok(())) => {
            ui.label(RichText::new("✔ transcribe.cpp found").small().weak());
        }
        ProbeStatus::Ready(Err(reason)) => {
            ui.label(
                RichText::new("⚠ transcribe.cpp not found")
                    .small()
                    .color(Color32::from_rgb(220, 160, 60)),
            )
            .on_hover_text(reason);
            ui.hyperlink_to(
                RichText::new("Get version 0.6.0, the cpu-vulkan archive").small(),
                "https://github.com/handy-computer/transcribe.cpp/releases/tag/v0.6.0",
            );
        }
    }
}
