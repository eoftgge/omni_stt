use super::layout::{label, row, section, settings_grid};
use crate::gui::theme;
use crate::settings::KeyStorage;
use crate::settings::languages::LanguageHint;
use crate::settings::provider::{
    ProviderType, SettingsProvider, SonioxSettings, VoskSettings, VoxtralDelay, VoxtralSettings,
};
use crate::stt::adapters::probe::{LibraryProbe, ProbeStatus};
use crate::stt::adapters::setup::{Needed, Setup, SetupEvent, download_dir};
use crate::stt::adapters::vosk::catalog::{self, Model};
use crate::stt::adapters::vosk::ffi::VoskApi;
use crate::stt::adapters::voxtral::ffi::EngineApi;
use crate::stt::adapters::voxtral::setup::{ENGINE, MODEL};
use eframe::egui::{self, Checkbox, Color32, ComboBox, Context, RichText, TextEdit, Ui};
use std::fmt::{Debug, Display};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::sync::oneshot;

#[derive(Clone, Copy)]
enum PickTarget {
    VoskModel,
    VoskLibrary,
    VoskDownloads,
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
                PickTarget::VoskModel
                | PickTarget::VoskDownloads
                | PickTarget::VoxtralDownloads => rfd::AsyncFileDialog::new().pick_folder().await,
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
                    PickTarget::VoskDownloads => provider.vosk.download_dir = picked,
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
    vosk_screen: &mut VoskScreen,
    voxtral_screen: &mut VoxtralScreen,
    file_picker: &mut FilePicker,
) {
    file_picker.poll(settings_provider);
    let vosk = &mut settings_provider.vosk;
    vosk_screen
        .download
        .poll(&mut vosk.model_path, &mut vosk.library_path);
    let voxtral = &mut settings_provider.voxtral;
    voxtral_screen
        .download
        .poll(&mut voxtral.model_path, &mut voxtral.library_path);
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
                ui_vosk_settings(ui, &mut settings_provider.vosk, vosk_screen, file_picker)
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
                    ui_searchable_combo(
                        ui,
                        format!("hint_{}", i),
                        hint,
                        LanguageHint::all().iter().copied(),
                    );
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
            ui_searchable_combo(
                ui,
                "target_lang",
                &mut soniox.target_language,
                LanguageHint::all().iter().copied(),
            );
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

/// A download running behind one of the offline providers.
#[derive(Default)]
struct Download {
    setup: Option<Setup>,
    error: Option<String>,
}

impl Download {
    /// Fills in the paths of what has been downloaded, also while another
    /// provider is shown.
    fn poll(&mut self, model_path: &mut PathBuf, library_path: &mut PathBuf) {
        while let Some(event) = self.setup.as_mut().and_then(Setup::poll) {
            match event {
                SetupEvent::Library(path) => *library_path = path,
                SetupEvent::Model(path) => *model_path = path,
                SetupEvent::Ended(error) => {
                    self.setup = None;
                    self.error = error;
                }
            }
        }
    }

    fn is_running(&self) -> bool {
        self.setup.is_some()
    }
}

/// What the Vosk settings keep between frames.
pub struct VoskScreen {
    probe: LibraryProbe,
    download: Download,
    /// Picked from the lists but not downloaded yet, with the model path of
    /// that moment: once the path changes, the lists follow it again.
    chosen: Option<(&'static Model, PathBuf)>,
}

impl Default for VoskScreen {
    fn default() -> Self {
        Self {
            probe: LibraryProbe::new(|path| VoskApi::load(path).map(|_| ())),
            download: Download::default(),
            chosen: None,
        }
    }
}

impl VoskScreen {
    /// `None` for a model of the user's own.
    fn selected(&self, vosk: &VoskSettings) -> Option<&'static Model> {
        if let Some((model, path)) = &self.chosen
            && *path == vosk.model_path
        {
            return Some(model);
        }
        if catalog::is_model(&vosk.model_path) {
            catalog::model_at(&vosk.model_path)
        } else {
            catalog::models_for(catalog::DEFAULT_LANGUAGE).next()
        }
    }

    /// A model that is already there is used at once.
    fn choose(&mut self, vosk: &mut VoskSettings, model: &'static Model) {
        let path = model.package.path_in(&download_dir(&vosk.download_dir));
        if catalog::is_model(&path) {
            vosk.model_path = path;
        }
        self.chosen = Some((model, vosk.model_path.clone()));
    }
}

fn ui_vosk_settings(
    ui: &mut Ui,
    vosk: &mut VoskSettings,
    screen: &mut VoskScreen,
    file_picker: &mut FilePicker,
) {
    let mut selected = screen.selected(vosk);

    settings_grid("vosk_grid").show(ui, |ui| {
        label(ui, "Language:");
        ui.add_enabled_ui(!screen.download.is_running(), |ui| {
            let mut language = selected.map_or("Other", |model| model.language);
            if ui_searchable_combo(ui, "vosk_language", &mut language, catalog::languages())
                && let Some(model) = catalog::models_for(language).next()
            {
                screen.choose(vosk, model);
                selected = Some(model);
            }
        });
        ui.end_row();

        if let Some(current) = selected {
            label(ui, "Size:");
            ui.add_enabled_ui(!screen.download.is_running(), |ui| {
                ComboBox::from_id_salt("vosk_size")
                    .selected_text(model_size(current))
                    .width(200.0)
                    .show_ui(ui, |ui| {
                        for model in catalog::models_for(current.language) {
                            if ui
                                .selectable_label(model == current, model_size(model))
                                .clicked()
                            {
                                screen.choose(vosk, model);
                                selected = Some(model);
                            }
                        }
                    });
            });
            ui.end_row();
        }

        let ctx = ui.ctx().clone();
        let library = screen
            .probe
            .check(&vosk.library_path, move || ctx.request_repaint());
        let library_missing = matches!(library, ProbeStatus::Ready(Err(_)));

        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
            label(ui, "Model:");
        });
        ui.vertical(|ui| {
            ui_path(
                ui,
                &mut vosk.model_path,
                "",
                "Pick the model folder",
                PickTarget::VoskModel,
                file_picker,
            );
            ui_model_hint(ui, &vosk.model_path);
        });
        ui.end_row();

        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
            label(ui, "Library:");
        });
        ui.vertical(|ui| {
            ui_path(
                ui,
                &mut vosk.library_path,
                "auto",
                "Pick libvosk",
                PickTarget::VoskLibrary,
                file_picker,
            );
            ui_library_hint(ui, library, "libvosk");
            if library_missing && catalog::LIBRARY.is_none() {
                ui.hyperlink_to(
                    RichText::new("Get it from the Vosk releases").small(),
                    "https://github.com/alphacep/vosk-api/releases",
                );
            }
        });
        ui.end_row();

        let is_used = |model: &&Model| {
            catalog::is_model(&vosk.model_path)
                && catalog::model_at(&vosk.model_path) == Some(*model)
        };
        let needed = Needed {
            model: selected
                .filter(|model| !is_used(model))
                .map(|model| &model.package),
            library: catalog::LIBRARY.as_ref().filter(|_| library_missing),
        };
        ui_download(
            ui,
            &mut vosk.download_dir,
            PickTarget::VoskDownloads,
            needed,
            &mut screen.download,
            file_picker,
        );
    });
}

fn model_size(model: &Model) -> String {
    format!("{}, {}", model.size, megabytes(model.package.asset.size))
}

/// What the Voxtral settings keep between frames.
pub struct VoxtralScreen {
    probe: LibraryProbe,
    download: Download,
}

impl Default for VoxtralScreen {
    fn default() -> Self {
        Self {
            probe: LibraryProbe::new(|path| EngineApi::load(path).map(|_| ())),
            download: Download::default(),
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
    let library = screen
        .probe
        .check(&voxtral.library_path, move || ctx.request_repaint());
    let library_missing = matches!(library, ProbeStatus::Ready(Err(_)));
    let needed = Needed {
        model: (!is_voxtral_model(&voxtral.model_path)).then_some(&MODEL),
        library: ENGINE.as_ref().filter(|_| library_missing),
    };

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
            ui_library_hint(ui, library, "transcribe.cpp");
        });
        ui.end_row();

        ui_download(
            ui,
            &mut voxtral.download_dir,
            PickTarget::VoxtralDownloads,
            needed,
            &mut screen.download,
            file_picker,
        );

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

/// The row with the folder and the button, there only while it has a use.
fn ui_download(
    ui: &mut Ui,
    dir: &mut PathBuf,
    target: PickTarget,
    needed: Needed,
    download: &mut Download,
    file_picker: &mut FilePicker,
) {
    if !download.is_running() && needed.is_nothing() {
        return;
    }
    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
        label(ui, "Download to:");
    });
    ui.vertical(|ui| {
        ui.add_enabled_ui(!download.is_running(), |ui| {
            ui_path(
                ui,
                dir,
                &download_dir(Path::new("")).display().to_string(),
                "Pick the folder to download to",
                target,
                file_picker,
            );
        });
        match &mut download.setup {
            Some(setup) => ui_download_progress(ui, setup),
            None => ui_download_button(ui, dir, needed, download),
        }
    });
    ui.end_row();
}

fn ui_download_progress(ui: &mut Ui, setup: &mut Setup) {
    let (done, total) = (setup.done(), setup.total());
    let text = if setup.is_cancelled() {
        "Stopping...".to_owned()
    } else if done >= total {
        "Checking and unpacking...".to_owned()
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
}

fn ui_download_button(ui: &mut Ui, dir: &Path, needed: Needed, download: &mut Download) {
    let what = match (needed.model, needed.library) {
        (Some(_), Some(_)) => "Download model and library",
        (Some(_), None) => "Download model",
        (None, _) => "Download library",
    };
    let button = egui::Button::new(format!("{what}, {}", megabytes(needed.size())))
        .fill(theme::ACCENT)
        .min_size(egui::vec2(235.0, 30.0));
    if ui.add(button).clicked() {
        let ctx = ui.ctx().clone();
        download.error = None;
        download.setup = Some(Setup::start(needed, download_dir(dir), move || {
            ctx.request_repaint()
        }));
    }
    if let Some(error) = &download.error {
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

/// True once another item has been picked.
fn ui_searchable_combo<T: Copy + PartialEq + Display>(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash + Debug,
    selected: &mut T,
    items: impl IntoIterator<Item = T>,
) -> bool {
    let before = *selected;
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
            for item in items {
                let name = item.to_string();
                if (query.is_empty() || name.to_lowercase().contains(&query))
                    && ui.selectable_value(selected, item, name).clicked()
                {
                    search_term.clear();
                }
            }
        });

    ui.data_mut(|d| d.insert_temp(id, search_term));
    *selected != before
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
            RichText::new("Download one below or pick its folder")
                .small()
                .weak(),
        );
    } else if catalog::is_model(path) {
        ui.label(RichText::new("✔ Looks like a Vosk model").small().weak());
    } else {
        ui.label(
            RichText::new("⚠ No am/ and conf/ inside — probably not a model folder")
                .small()
                .color(Color32::from_rgb(220, 160, 60)),
        );
    }
}

fn ui_library_hint(ui: &mut Ui, status: ProbeStatus<'_>, name: &str) {
    match status {
        ProbeStatus::Checking => {
            ui.label(RichText::new(format!("Checking {name}...")).small().weak());
        }
        ProbeStatus::Ready(Ok(())) => {
            ui.label(RichText::new(format!("✔ {name} found")).small().weak());
        }
        ProbeStatus::Ready(Err(reason)) => {
            ui.label(
                RichText::new(format!("⚠ {name} not found"))
                    .small()
                    .color(Color32::from_rgb(220, 160, 60)),
            )
            .on_hover_text(reason);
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
