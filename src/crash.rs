#[cfg(test)]
mod tests;

use crate::TOOLTIP;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use time::OffsetDateTime;

const CRASH_LOG: &str = "logs/crash.log";

/// Set once the window is up. From then on a crash is only written down: a
/// message box over someone's film or talk would help nobody.
static STARTED: AtomicBool = AtomicBool::new(false);

pub fn mark_started() {
    STARTED.store(true, Ordering::Relaxed);
}

pub fn has_started() -> bool {
    STARTED.load(Ordering::Relaxed)
}

/// Release builds have no console and logging to a file is off by default, so
/// without this a panic leaves no trace at all.
pub fn install_panic_hook() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default(info);
        let text = info.to_string();
        record(Path::new(CRASH_LOG), &text);

        // On its own thread, so the box does not pump messages into a window
        // that is in the middle of panicking. macOS allows dialogs on the main
        // thread only.
        if cfg!(windows) && !has_started() {
            let _ = std::thread::spawn(move || show(&text)).join();
        }
    }));
}

/// Reports an error the application cannot continue after. Main thread only.
pub fn report(text: &str) {
    record(Path::new(CRASH_LOG), text);
    if !has_started() {
        show(text);
    }
}

fn show(text: &str) {
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title(TOOLTIP)
        .set_description(format!(
            "{TOOLTIP} could not start.\n\n{text}\n\nDetails are in {CRASH_LOG}."
        ))
        .show();
}

/// Errors are ignored: there is nowhere left to report them.
fn record(path: &Path, text: &str) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path);
    if let Ok(mut file) = file {
        let _ = writeln!(
            file,
            "{} v{}: {text}\n",
            OffsetDateTime::now_utc(),
            env!("CARGO_PKG_VERSION")
        );
    }
}
