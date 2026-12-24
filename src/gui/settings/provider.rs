use super::layout::{label, row, section, settings_grid};
use crate::gui::theme;
use crate::settings::KeyStorage;
use crate::settings::languages::LanguageHint;
use crate::settings::provider::{
    ProviderType, SettingsProvider, SonioxSettings, VoskSettings, VoxtralDelay, VoxtralSettings,
};
use crate::stt::adapters::probe::{LibraryProbe, ProbeStatus};
use crate::stt::adapters::voxtral::ffi::EngineApi;
use crate::stt::adapters::voxtral::setup::{Needed, Setup, SetupEvent, default_dir};
use eframe::egui::{self, Checkbox, Color32, ComboBox, Context, RichText, TextEdit, Ui};
use std::fmt::Debug;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::sync::oneshot;

#[derive(Clone, Copy)]
enum PickTarget {
    VoskModel,
    VoskLibrary,
    VoxtralModel,
    VoxtralLibrary,
    VoxtralDownloads,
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
                PickTarget::VoskModel | PickTarget::VoxtralDownloads => {
                    rfd::AsyncFileDialog::new().pick_folder().await
                }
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
                    PickTarget::VoxtralDownloads => provider.voxtral.download_dir = picked,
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
    voxtral_screen: &mut VoxtralScreen,
    file_picker: &mut FilePicker,
) {
    file_picker.poll(settings_provider);
    voxtral_screen.poll(&mut settings_provider.voxtral);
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
                voxtral_screen,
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

/// What the Voxtral settings keep between frames.
pub struct VoxtralScreen {
    probe: LibraryProbe,
    setup: Option<Setup>,
    error: Option<String>,
}

impl Default for VoxtralScreen {
    fn default() -> Self {
        Self {
            probe: LibraryProbe::new(|path| EngineApi::load(path).map(|_| ())),
            setup: None,
            error: None,
        }
    }
}

impl VoxtralScreen {
    /// Fills in the paths of what has been downloaded, also while another
    /// provider is shown.
    fn poll(&mut self, voxtral: &mut VoxtralSettings) {
        while let Some(event) = self.setup.as_mut().and_then(Setup::poll) {
            match event {
                SetupEvent::Library(path) => voxtral.library_path = path,
                SetupEvent::Model(path) => voxtral.model_path = path,
                SetupEvent::Ended(error) => {
                    self.setup = None;
                    self.error = error;
                }
            }
        }
    }
}

fn ui_voxtral_settings(
    ui: &mut Ui,
    voxtral: &mut VoxtralSettings,
    screen: &mut VoxtralScreen,
    file_picker: &mut FilePicker,
) {
    let ctx = ui.ctx().clone();
    let VoxtralScreen {
        probe,
        setup,
        error,
    } = screen;
    let library = probe.check(&voxtral.library_path, move || ctx.request_repaint());
    let needed = Needed {
        model: !is_voxtral_model(&voxtral.model_path),
        library: matches!(library, ProbeStatus::Ready(Err(_))),
    }
    .downloadable();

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
            ui_engine_hint(ui, library);
        });
        ui.end_row();

        if setup.is_some() || !needed.is_nothing() {
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                label(ui, "Download to:");
            });
            ui.vertical(|ui| {
                ui.add_enabled_ui(setup.is_none(), |ui| {
                    ui_path(
                        ui,
                        &mut voxtral.download_dir,
                        &default_dir().display().to_string(),
                        "Pick the folder to download to",
                        PickTarget::VoxtralDownloads,
                        file_picker,
                    );
                });
                ui_voxtral_download(ui, &voxtral.download_dir, needed, setup, error);
            });
            ui.end_row();
        }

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

fn ui_voxtral_download(
    ui: &mut Ui,
    dir: &Path,
    needed: Needed,
    setup: &mut Option<Setup>,
    error: &mut Option<String>,
) {
    if let Some(setup) = setup {
        let (done, total) = (setup.done(), setup.total());
        let text = if setup.is_cancelled() {
            "Stopping...".to_owned()
        } else if done >= total {
            "Checking...".to_owned()
        } else {
            format!(
                "{} of {}, {}/s",
                megabytes(done),
                megabytes(total),
                megabytes(setup.speed())
            )
        };
        ui.add(egui::ProgressBar::new(done as f32 / total.max(1) as f32).desired_width(235.0));
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!setup.is_cancelled(), egui::Button::new("Cancel"))
                .on_hover_text("What has been downloaded is kept for the next time")
                .clicked()
            {
                setup.cancel();
            }
            ui.label(RichText::new(text).small().weak());
        });
        ui.ctx().request_repaint_after(Duration::from_millis(250));
        return;
    }

    let what = match (needed.model, needed.library) {
        (true, true) => "Download model and library",
        (true, false) => "Download model",
        (false, _) => "Download library",
    };
    let button = egui::Button::new(format!("{what}, {}", megabytes(needed.size())))
        .fill(theme::ACCENT)
        .min_size(egui::vec2(235.0, 30.0));
    if ui.add(button).clicked() {
        let dir = if dir.as_os_str().is_empty() {
            default_dir()
        } else {
            dir.to_path_buf()
        };
        let ctx = ui.ctx().clone();
        *error = None;
        *setup = Some(Setup::start(needed, dir, move || ctx.request_repaint()));
    }
    if let Some(error) = error {
        ui.add(
            egui::Label::new(
                RichText::new(format!("⚠ {error}"))
                    .small()
                    .color(Color32::from_rgb(220, 160, 60)),
            )
            .wrap(),
        );
    }
}

/// The way downloads are usually shown: 1 GB is 1000 MB.
fn megabytes(bytes: u64) -> String {
    let megabytes = bytes as f64 / 1e6;
    if megabytes >= 1000.0 {
        format!("{:.1} GB", megabytes / 1000.0)
    } else {
        format!("{megabytes:.0} MB")
    }
}

fn is_voxtral_model(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "gguf") && path.is_file()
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
    if is_voxtral_model(path) {
        ui.label(RichText::new("✔ Model file found").small().weak());
    } else if path.as_os_str().is_empty() {
        ui.label(
            RichText::new("Download it below or pick a .gguf file")
                .small()
                .weak(),
        );
    } else {
        ui.label(
            RichText::new("⚠ No .gguf file there")
                .small()
                .color(Color32::from_rgb(220, 160, 60)),
        );
    }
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
        }
    }
}
