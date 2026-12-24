use crate::event::{PipelineEvent, StopReason};
use crate::gui::Notify;
use crate::gui::overlay::draw_subtitles;
use crate::gui::settings::{SettingsScreen, show_settings_window, start};
use crate::gui::state::{AppState, LoadingOutcome, Overlay, PendingState, StateManager};
use crate::gui::theme;
use crate::gui::tray::{AppTray, TrayAction};
use crate::pipeline::Pipeline;
use crate::process::logger::TracingControl;
use crate::settings::SettingsManager;
use crate::settings::general::SettingsGeneral;
use crate::subtitles::store::TranscriptionStore;
use crate::subtitles::transcript::TranscriptWriter;
use eframe::App;
use eframe::egui::{
    Align, Area, Button, Color32, Context, Id, Layout, Order, RichText, Ui, ViewportCommand,
    Visuals, WindowLevel, vec2,
};
use egui_toast::{ToastKind, Toasts};
use std::time::Duration;

/// Ends the one message about a stop nothing will recover from. After it the
/// screen stays clear, and only the tray icon says that subtitles are off.
const STOPPED_HINT: &str = "Subtitles are off. Restart them from the tray icon.";

/// How long the last subtitles stay up once nobody is speaking.
const SILENCE_TIMEOUT: Duration = Duration::from_secs(15);

/// Roughly the text and the button of the loading screen, to centre them.
const LOADING_HEIGHT: f32 = 80.0;

pub struct SubtitlesApp {
    settings_manager: SettingsManager,
    store: TranscriptionStore,
    toasts: Toasts,
    state_manager: StateManager,
    frame_counter: u64,
    tray: AppTray,
    tracing_control: TracingControl,
    screen: SettingsScreen,
    transcript: Option<TranscriptWriter>,
}

impl SubtitlesApp {
    pub fn new(
        settings_manager: SettingsManager,
        tracing_control: TracingControl,
        tray: AppTray,
        hide_during_restyle: bool,
    ) -> Self {
        let mut toasts = Toasts::default();
        if settings_manager.is_unread() {
            toasts.error("Could not read omni.toml, using default settings for now");
        }

        Self {
            store: TranscriptionStore::new(settings_manager.settings.ui.max_blocks),
            toasts,
            state_manager: StateManager::new(hide_during_restyle),
            frame_counter: 0,
            screen: SettingsScreen::new(),
            settings_manager,
            tracing_control,
            tray,
            transcript: None,
        }
    }
}

impl App for SubtitlesApp {
    /// Everything but the drawing. eframe calls this before every `ui`, and
    /// alone while the window is minimized: the tray has to work then too.
    fn logic(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        let state_manager = &mut self.state_manager;

        match self.tray.poll() {
            Some(Ok(action)) => match action {
                TrayAction::OpenSettings => state_manager.switch(PendingState::Settings),
                // From the settings the same checks as their Start button: a
                // missing API key should say so, not fail to connect.
                TrayAction::Start if matches!(state_manager.app_state(), AppState::Settings) => {
                    start(
                        &mut self.settings_manager,
                        state_manager,
                        &mut self.toasts,
                        false,
                    )
                }
                TrayAction::Start => {
                    self.toasts.info("Restarting subtitles...");
                    state_manager.switch(PendingState::Overlay)
                }
                TrayAction::Quit => {
                    // The last words may keep the process for another second.
                    ctx.send_viewport_cmd(ViewportCommand::Visible(false));
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            },
            Some(Err(e)) => {
                tracing::error!("Tray unavailable: {e}");
                self.tray.set_failed();
                self.toasts
                    .error("Tray unavailable: there will be no way to exit the overlay");
            }
            None => {}
        }

        let settings = &self.settings_manager.settings;
        if let Err(err) =
            state_manager.resolve(ctx, &mut self.store, settings, &mut self.screen.devices)
        {
            self.toasts.error(format!("{err:?}"));
        }

        state_manager.poll_finishing(ctx, &mut self.store);
        match state_manager.poll_loading(ctx, &settings.ui) {
            Ok(LoadingOutcome::Ready) => self.toasts.info("Starting subtitles overlay..."),
            Ok(_) => {}
            Err(e) => self.toasts.error(e.to_string()),
        }
        if let Err(e) = state_manager.poll_overlay(ctx, settings, &mut self.screen.devices) {
            tracing::error!("Restart failed: {e}");
            self.toasts.error(format!("{e}\n{STOPPED_HINT}"));
        }
        state_manager.follow_screens(ctx, &settings.ui);
        self.tray.set_status(state_manager.tray_status());

        if let AppState::Overlay(overlay) = state_manager.app_state_mut() {
            self.store.clear_if_silent(SILENCE_TIMEOUT);
            if let Some(last_activity) = self.store.last_activity() {
                let elapsed = last_activity.elapsed();
                if elapsed < SILENCE_TIMEOUT {
                    ctx.request_repaint_after(SILENCE_TIMEOUT - elapsed);
                }
            }

            if let Overlay::Running {
                pipeline, resumed, ..
            } = overlay
                && let Some(reason) =
                    process_events(pipeline, *resumed, &mut self.store, &mut self.toasts)
            {
                if let StopReason::Failed(e) = &reason {
                    self.toasts.error(format!("{e}\n{STOPPED_HINT}"));
                }
                state_manager.pipeline_stopped(ctx, &reason);
            }
        }

        let general = &mut self.settings_manager.settings.general;
        sync_transcript(&mut self.transcript, general, &mut self.toasts);

        for block in self.store.take_completed() {
            if let Some(writer) = &mut self.transcript {
                writer.write(&block);
            }
        }

        self.tracing_control
            .sync(&self.settings_manager.settings.general);
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let state_manager = &mut self.state_manager;

        match state_manager.app_state() {
            AppState::Settings => show_settings_window(
                ui,
                &mut self.settings_manager,
                state_manager,
                &mut self.toasts,
                self.tray.is_failed(),
                &mut self.screen,
            ),
            AppState::Loading(_) => {
                let t = ui.ctx().input(|i| i.time);
                let pulse = 0.5 + 0.5 * ((t as f32) * 4.0).sin();
                let alpha = (120.0 + pulse * 135.0) as u8;

                ui.vertical_centered(|ui| {
                    ui.add_space((ui.available_height() - LOADING_HEIGHT) / 2.0);
                    let dots = (t * 2.0) as usize % 4;
                    let text = format!("Loading model{}", ".".repeat(dots));
                    ui.label(
                        RichText::new(text)
                            .size(20.0)
                            .color(Color32::from_white_alpha(alpha)),
                    );
                    ui.add_space(16.0);
                    let cancel = Button::new("Cancel")
                        .min_size(vec2(120.0, 36.0))
                        .fill(theme::HOVER);
                    if ui.add(cancel).clicked() {
                        state_manager.switch(PendingState::Settings);
                    }
                });
                ui.ctx().request_repaint();
            }
            AppState::Overlay(_) => {
                let ctx = ui.ctx();
                let settings_ui = &self.settings_manager.settings.ui;
                if settings_ui.enable_high_priority && self.frame_counter >= 100 {
                    ctx.send_viewport_cmd(ViewportCommand::WindowLevel(WindowLevel::AlwaysOnTop));
                    self.frame_counter = 0;
                }

                let (anchor, offset) = settings_ui.get_anchor();

                Area::new(Id::unique("subtitles_area"))
                    .anchor(anchor, offset)
                    .order(Order::Foreground)
                    .show(ctx, |ui| {
                        ui.with_layout(Layout::top_down(Align::LEFT), |ui| {
                            draw_subtitles(
                                ui,
                                &self.store,
                                settings_ui.font_size as f32,
                                settings_ui.text_color(),
                                settings_ui.background_color(),
                                settings_ui.is_text_outline,
                                settings_ui.max_lines,
                            );
                        });
                    });

                self.frame_counter += 1;
            }
        }

        self.toasts.show(ui);
    }

    fn clear_color(&self, visuals: &Visuals) -> [f32; 4] {
        self.state_manager.color(visuals)
    }
}

impl Drop for SubtitlesApp {
    fn drop(&mut self) {
        // Only what the user changed: writing regardless would put defaults over
        // a config that failed to load.
        if self.settings_manager.is_unsaved_changes()
            && let Err(e) = self.settings_manager.save()
        {
            tracing::error!("Failed to save settings on exit: {e}");
        }

        self.state_manager.finish_now(&mut self.store);
        for block in self.store.take_completed() {
            if let Some(writer) = &mut self.transcript {
                writer.write(&block);
            }
        }
    }
}

fn sync_transcript(
    writer: &mut Option<TranscriptWriter>,
    general: &mut SettingsGeneral,
    toasts: &mut Toasts,
) {
    match (general.save_transcripts, writer.is_some()) {
        (true, false) => match TranscriptWriter::open() {
            Ok(opened) => *writer = Some(opened),
            Err(e) => {
                toasts.error(format!("Cannot save transcripts: {e}"));
                general.save_transcripts = false;
            }
        },
        (false, true) => *writer = None,
        _ => {}
    }
}

/// Returns the reason once the pipeline has stopped.
fn process_events(
    pipeline: &mut Pipeline,
    resumed: bool,
    store: &mut TranscriptionStore,
    toasts: &mut Toasts,
) -> Option<StopReason> {
    while let Ok(event) = pipeline.receiver.try_recv() {
        match event {
            PipelineEvent::Transcript(data) => {
                store.update(data);
            }
            PipelineEvent::Interim(segments) => store.update_interim(segments),
            PipelineEvent::Warning(msg) => toasts.warn(msg),
            // brief: either other sources carry on or a restart follows
            PipelineEvent::AudioLost(msg) => toasts.notify(ToastKind::Warning, 2.0, msg),
            PipelineEvent::Stopped(reason) => return Some(reason),
            PipelineEvent::Connected(flag_first_connection) => {
                store.ensure_separator();
                if flag_first_connection && !resumed {
                    toasts.info("Connected to speech server!");
                }
            }
            PipelineEvent::Disconnected => {
                // deliberately shorter than the warning default: this fires on
                // every reconnect and would be obtrusive at five seconds
                toasts.notify(ToastKind::Warning, 2.0, "Connection lost. Reconnecting...");
            }
        };
    }
    None
}
