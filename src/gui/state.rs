#[cfg(test)]
mod tests;

use crate::SETTINGS_WINDOW_SIZE;
use crate::audio::captures::STABLE_RUN;
use crate::audio::device::{AvailableDevice, MappableAvailableDevices};
use crate::errors::OmniSttErrors;
use crate::event::{PipelineEvent, StopReason};
use crate::gui::monitor;
use crate::gui::tray::TrayStatus;
use crate::pipeline::Pipeline;
use crate::settings::SettingsApp;
use crate::settings::subtitles::SettingsUI;
use crate::stt::worker::backoff;
use crate::subtitles::store::TranscriptionStore;
use eframe::egui::{Context, Pos2, ViewportCommand, Visuals, WindowLevel};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::error::TryRecvError;
use tokio::sync::oneshot;
use tokio_util::sync::{CancellationToken, DropGuard};

/// How often a running overlay looks at the screens. Listing them is a few
/// system calls, and a switch to or from a projector takes Windows a second or
/// two anyway.
const SCREEN_CHECK_INTERVAL: Duration = Duration::from_secs(2);

/// How long a pipeline the user has stopped may take to hand over the last
/// words: a little more than the worker's own `DRAIN_TIMEOUT`.
const FINISH_TIMEOUT: Duration = Duration::from_millis(1500);

/// Windows keeps a per-window GDI redirection surface alongside the real
/// composition, and resizing a layered window from small-and-opaque to
/// maximized-and-transparent leaves the old bitmap in it forever. The
/// desktop never shows it, but GDI-path screen capture does — a white
/// rectangle the size of the settings window. Hiding the window makes the
/// compositor drop that surface, the same way minimizing does.
///
/// Only with DX12 or Vulkan. A GL window never becomes visible again after being hidden, and GL
/// presents through the redirection surface itself, so it has nothing stale.
fn apply_overlay_window(
    ctx: &Context,
    settings: &SettingsUI,
    hide_during_restyle: bool,
) -> Option<Pos2> {
    if hide_during_restyle {
        ctx.send_viewport_cmd(ViewportCommand::Visible(false));
    }
    unminimize(ctx);

    let origin = settings
        .monitor
        .as_deref()
        .and_then(|name| monitor::move_to(ctx, name));

    ctx.send_viewport_cmd(ViewportCommand::Decorations(false));
    ctx.send_viewport_cmd(ViewportCommand::Transparent(true));
    ctx.send_viewport_cmd(ViewportCommand::MousePassthrough(true));
    ctx.send_viewport_cmd(ViewportCommand::Maximized(true));
    if settings.enable_high_priority {
        ctx.send_viewport_cmd(ViewportCommand::WindowLevel(WindowLevel::AlwaysOnTop));
    }
    if hide_during_restyle {
        ctx.send_viewport_cmd(ViewportCommand::Visible(true));
    }

    origin
}

/// Puts a running overlay over the right screen after the screens changed
/// under it. Moving a maximized window leaves it half-restored, so it is
/// restored first and maximized again where it belongs.
fn relocate_overlay_window(ctx: &Context, settings: &SettingsUI, hide_during_restyle: bool) {
    if hide_during_restyle {
        ctx.send_viewport_cmd(ViewportCommand::Visible(false));
    }

    ctx.send_viewport_cmd(ViewportCommand::Maximized(false));
    if let Some(display) = monitor::target(settings.monitor.as_deref()) {
        monitor::center_on(ctx, &display);
    }
    ctx.send_viewport_cmd(ViewportCommand::Maximized(true));
    if settings.enable_high_priority {
        ctx.send_viewport_cmd(ViewportCommand::WindowLevel(WindowLevel::AlwaysOnTop));
    }

    if hide_during_restyle {
        ctx.send_viewport_cmd(ViewportCommand::Visible(true));
    }
}

/// Started or opened from the tray, the window may be minimized, and nothing
/// else brings it back.
fn unminimize(ctx: &Context) {
    if ctx.input(|i| i.viewport().minimized.unwrap_or(false)) {
        ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
    }
}

fn apply_settings_window(ctx: &Context) {
    unminimize(ctx);
    ctx.send_viewport_cmd(ViewportCommand::Transparent(false));
    ctx.send_viewport_cmd(ViewportCommand::MousePassthrough(false));
    ctx.send_viewport_cmd(ViewportCommand::Resizable(false));
    ctx.send_viewport_cmd(ViewportCommand::WindowLevel(WindowLevel::Normal));
    ctx.send_viewport_cmd(ViewportCommand::Maximized(false));
    ctx.send_viewport_cmd(ViewportCommand::InnerSize(SETTINGS_WINDOW_SIZE));
}

pub struct StateManager {
    app_state: AppState,
    pending_state: Option<PendingState>,
    hide_during_restyle: bool,
    /// Where the settings window stood before the overlay moved to another
    /// monitor, in physical pixels; put back on the way out.
    settings_origin: Option<Pos2>,
    /// The screens as the running overlay last saw them.
    screens: Option<monitor::Screens>,
    next_screen_check: Instant,
    /// Restarts in a row since audio last worked; 0 while nothing is wrong.
    audio_attempts: u32,
    /// Stopped by the user, with the last words still on their way.
    finishing: Option<Finishing>,
}

struct Finishing {
    pipeline: Pipeline,
    deadline: Instant,
}

impl Finishing {
    /// False once nothing more will come.
    fn poll(&mut self, store: &mut TranscriptionStore) -> bool {
        loop {
            match self.pipeline.receiver.try_recv() {
                Ok(PipelineEvent::Transcript(data)) => store.update(data),
                Ok(PipelineEvent::Interim(segments)) => store.update_interim(segments),
                Ok(PipelineEvent::Connected(_)) => store.ensure_separator(),
                Ok(PipelineEvent::Stopped(_)) | Err(TryRecvError::Disconnected) => return false,
                Ok(_) => {}
                Err(TryRecvError::Empty) => return Instant::now() < self.deadline,
            }
        }
    }
}

pub enum LoadingOutcome {
    Pending,
    Ready,
    Idle,
}

#[derive(Clone, Copy)]
pub enum PendingState {
    Settings,
    Overlay,
}

pub enum AppState {
    Settings,
    Loading(Loading),
    Overlay(Overlay),
}

/// What is behind the overlay window. Whatever happens to the pipeline, the
/// window stays as it is: someone is watching a film or giving a talk under it,
/// and a settings window popping up would be worse than missing subtitles.
pub enum Overlay {
    Running {
        pipeline: Pipeline,
        since: Instant,
        /// Came back by itself, so it does not announce itself on screen.
        resumed: bool,
    },
    /// No audio to capture. Tried again at `retry_at`, for as long as it takes:
    /// headphones may come back in an hour.
    WaitingForAudio {
        retry_at: Instant,
    },
    Restarting(Loading),
    /// Restarting would fail the same way, so it is left to the user.
    Stopped,
}

/// A pipeline starting in the background; dropping it cancels the start.
pub struct Loading {
    rx: oneshot::Receiver<Result<Pipeline, OmniSttErrors>>,
    _cancel: DropGuard,
}

impl Loading {
    fn spawn(ctx: &Context, settings: &SettingsApp, devices: Vec<AvailableDevice>) -> Self {
        let (tx, rx) = oneshot::channel();
        let cancel = CancellationToken::new();
        let load_cancel = cancel.clone();
        let settings = settings.clone();
        let ctx = ctx.clone();

        tokio::spawn(async move {
            let ctx_for_events = ctx.clone();
            tokio::select! {
                _ = load_cancel.cancelled() => {
                    tracing::info!("Pipeline loading cancelled");
                }
                result = Pipeline::start(&settings, devices, move || {
                    ctx_for_events.request_repaint()
                }) => {
                    let _ = tx.send(result);
                    ctx.request_repaint();
                }
            }
        });

        Self {
            rx,
            _cancel: cancel.drop_guard(),
        }
    }

    /// `None` while still loading.
    fn poll(&mut self) -> Option<Result<Pipeline, OmniSttErrors>> {
        match self.rx.try_recv() {
            Ok(result) => Some(result),
            Err(oneshot::error::TryRecvError::Empty) => None,
            Err(oneshot::error::TryRecvError::Closed) => Some(Err(OmniSttErrors::Internal(
                "Model loading task failed".into(),
            ))),
        }
    }
}

impl StateManager {
    pub fn new(hide_during_restyle: bool) -> Self {
        Self {
            hide_during_restyle,
            app_state: AppState::Settings,
            pending_state: Some(PendingState::Settings),
            settings_origin: None,
            screens: None,
            next_screen_check: Instant::now(),
            audio_attempts: 0,
            finishing: None,
        }
    }

    pub fn switch(&mut self, new_state: PendingState) {
        self.pending_state = Some(new_state);
    }

    pub fn resolve(
        &mut self,
        ctx: &Context,
        store: &mut TranscriptionStore,
        settings: &SettingsApp,
        devices: &mut MappableAvailableDevices,
    ) -> Result<(), OmniSttErrors> {
        let Some(resolved) = self.pending_state.take() else {
            return Ok(());
        };

        match resolved {
            PendingState::Settings => {
                self.begin_finishing(store);
                devices.refresh();
                apply_settings_window(ctx);
                if let Some(origin) = self.settings_origin.take() {
                    monitor::restore(ctx, origin);
                }
                self.screens = None;
            }
            PendingState::Overlay => {
                // Two pipelines must not write to one store.
                if self.finishing.take().is_some() {
                    store.finish();
                }
                store.resize(settings.ui.max_blocks);
                self.audio_attempts = 0;

                // A restart from the tray: the window is already in place.
                if matches!(self.app_state, AppState::Overlay(_)) {
                    self.restart(ctx, settings, devices);
                    return Ok(());
                }

                let devices_to_open = devices.resolve(&settings.audio.sources);
                if devices_to_open.is_empty() {
                    return Err(OmniSttErrors::NotFoundAudioDevice);
                }

                self.app_state = AppState::Loading(Loading::spawn(ctx, settings, devices_to_open));
                ctx.request_repaint();
            }
        }
        Ok(())
    }

    /// Leaves whatever is running for the settings. The last words are waited
    /// for in the background: the window switches at once.
    fn begin_finishing(&mut self, store: &mut TranscriptionStore) {
        match std::mem::replace(&mut self.app_state, AppState::Settings) {
            AppState::Overlay(Overlay::Running { pipeline, .. }) => {
                pipeline.finish();
                self.finishing = Some(Finishing {
                    pipeline,
                    deadline: Instant::now() + FINISH_TIMEOUT,
                });
            }
            _ if self.finishing.is_none() => store.finish(),
            _ => {}
        }
    }

    pub fn poll_finishing(&mut self, ctx: &Context, store: &mut TranscriptionStore) {
        let Some(finishing) = &mut self.finishing else {
            return;
        };
        if finishing.poll(store) {
            ctx.request_repaint_after(finishing.deadline.saturating_duration_since(Instant::now()));
        } else {
            self.finishing = None;
            store.finish();
        }
    }

    /// The same on exit, where there is no next frame to wait for.
    pub fn finish_now(&mut self, store: &mut TranscriptionStore) {
        self.begin_finishing(store);
        if let Some(mut finishing) = self.finishing.take() {
            while finishing.poll(store) {
                std::thread::sleep(Duration::from_millis(10));
            }
            store.finish();
        }
    }

    pub fn poll_loading(
        &mut self,
        ctx: &Context,
        settings: &SettingsUI,
    ) -> Result<LoadingOutcome, OmniSttErrors> {
        let AppState::Loading(loading) = &mut self.app_state else {
            return Ok(LoadingOutcome::Idle);
        };

        match loading.poll() {
            Some(Ok(pipeline)) => {
                self.settings_origin =
                    apply_overlay_window(ctx, settings, self.hide_during_restyle);
                self.screens = monitor::Screens::current();
                self.next_screen_check = Instant::now() + SCREEN_CHECK_INTERVAL;
                self.app_state = AppState::Overlay(self.running(pipeline));
                Ok(LoadingOutcome::Ready)
            }
            Some(Err(e)) => {
                self.switch(PendingState::Settings);
                Err(e)
            }
            None => {
                ctx.request_repaint();
                Ok(LoadingOutcome::Pending)
            }
        }
    }

    /// Takes in the pipeline's last event. The pipeline is dropped here, which
    /// also releases the microphone.
    pub fn pipeline_stopped(&mut self, ctx: &Context, reason: &StopReason) {
        let AppState::Overlay(overlay) = &self.app_state else {
            return;
        };
        if matches!(overlay, Overlay::Running { since, .. } if since.elapsed() >= STABLE_RUN) {
            self.audio_attempts = 0;
        }

        self.app_state = AppState::Overlay(match reason {
            StopReason::AudioEnded => self.wait_for_audio(),
            StopReason::Failed(_) => Overlay::Stopped,
        });
        ctx.request_repaint();
    }

    /// Brings the audio back when its time comes. An error means the overlay
    /// has stopped for good and the user should hear about it once.
    pub fn poll_overlay(
        &mut self,
        ctx: &Context,
        settings: &SettingsApp,
        devices: &mut MappableAvailableDevices,
    ) -> Result<(), OmniSttErrors> {
        let AppState::Overlay(overlay) = &mut self.app_state else {
            return Ok(());
        };

        match overlay {
            Overlay::Running { .. } | Overlay::Stopped => Ok(()),
            Overlay::WaitingForAudio { retry_at } => {
                let left = retry_at.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    self.restart(ctx, settings, devices);
                } else {
                    ctx.request_repaint_after(left);
                }
                Ok(())
            }
            Overlay::Restarting(loading) => {
                let Some(result) = loading.poll() else {
                    return Ok(());
                };
                let (next, outcome) = match result {
                    Ok(pipeline) => (self.running(pipeline), Ok(())),
                    Err(e @ (OmniSttErrors::Audio(_) | OmniSttErrors::NotFoundAudioDevice)) => {
                        tracing::warn!("Audio is still unavailable: {e}");
                        (self.wait_for_audio(), Ok(()))
                    }
                    Err(e) => (Overlay::Stopped, Err(e)),
                };
                self.app_state = AppState::Overlay(next);
                ctx.request_repaint();
                outcome
            }
        }
    }

    fn restart(
        &mut self,
        ctx: &Context,
        settings: &SettingsApp,
        devices: &mut MappableAvailableDevices,
    ) {
        devices.refresh();
        let found = devices.resolve(&settings.audio.sources);
        self.app_state = AppState::Overlay(if found.is_empty() {
            self.wait_for_audio()
        } else {
            Overlay::Restarting(Loading::spawn(ctx, settings, found))
        });
        ctx.request_repaint();
    }

    fn running(&self, pipeline: Pipeline) -> Overlay {
        Overlay::Running {
            pipeline,
            since: Instant::now(),
            resumed: self.audio_attempts > 0,
        }
    }

    fn wait_for_audio(&mut self) -> Overlay {
        self.audio_attempts = self.audio_attempts.saturating_add(1);
        let delay = backoff(self.audio_attempts);
        tracing::info!("No audio, trying again in {delay:?}");
        Overlay::WaitingForAudio {
            retry_at: Instant::now() + delay,
        }
    }

    /// Moves the running overlay when the screens change under it, checked
    /// every `SCREEN_CHECK_INTERVAL`. PowerPoint's presenter view switches
    /// Windows from duplicate to extend when a slideshow starts and back when
    /// it ends; without this the subtitles stay where they were placed at
    /// Start, not where the slides are.
    pub fn follow_screens(&mut self, ctx: &Context, settings: &SettingsUI) {
        if !matches!(self.app_state, AppState::Overlay(_)) {
            return;
        }
        // The overlay only repaints when text arrives; check in silence too.
        ctx.request_repaint_after(SCREEN_CHECK_INTERVAL);

        let now = Instant::now();
        if now < self.next_screen_check {
            return;
        }
        self.next_screen_check = now + SCREEN_CHECK_INTERVAL;

        let Some(current) = monitor::Screens::current() else {
            return;
        };
        if self.screens.as_ref() == Some(&current) {
            return;
        }
        if self.screens.replace(current).is_some() {
            tracing::info!("Screens changed, moving the overlay");
            relocate_overlay_window(ctx, settings, self.hide_during_restyle);
        }
    }

    pub fn tray_status(&self) -> TrayStatus {
        match &self.app_state {
            AppState::Settings => TrayStatus::Settings,
            AppState::Overlay(Overlay::WaitingForAudio { .. }) => TrayStatus::NoAudio,
            AppState::Overlay(Overlay::Stopped) => TrayStatus::Stopped,
            AppState::Loading(_) | AppState::Overlay(_) => TrayStatus::Running,
        }
    }

    pub fn app_state(&self) -> &AppState {
        &self.app_state
    }

    pub fn app_state_mut(&mut self) -> &mut AppState {
        &mut self.app_state
    }

    pub fn color(&self, visuals: &Visuals) -> [f32; 4] {
        match self.app_state() {
            AppState::Overlay(_) => [0.0, 0.0, 0.0, 0.0],
            _ => visuals.window_fill().to_normalized_gamma_f32(),
        }
    }
}
