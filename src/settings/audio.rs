#[cfg(test)]
mod tests;

use crate::audio::device::{AudioSource, DeviceKind};
use serde::{Deserialize, Serialize};

#[derive(Deserialize, Serialize, Clone, PartialEq, Eq, Hash)]
#[serde(default)]
pub struct SettingsAudio {
    pub(crate) sources: Vec<AudioSource>,
    pub(crate) hangover_chunks: usize,
    pub(crate) vad_threshold: u32,
}

impl SettingsAudio {
    /// With nothing picked the system audio is listened to, so it counts as
    /// ticked.
    pub fn is_ticked(&self, source: &AudioSource) -> bool {
        self.sources.contains(source)
            || (!self.is_picked() && *source == AudioSource::default_of(DeviceKind::Output))
    }

    /// A click on the source. Unticking the last one brings back the system
    /// audio: something has to be listened to.
    pub fn toggle(&mut self, source: AudioSource) {
        if self.is_ticked(&source) {
            self.sources.retain(|saved| *saved != source);
            return;
        }
        // It was ticked on the screen, and a microphone does not replace it.
        // On Linux it may: system audio is among the inputs there.
        if !self.is_picked() && source.kind == DeviceKind::Input && !cfg!(target_os = "linux") {
            self.sources
                .push(AudioSource::default_of(DeviceKind::Output));
        }
        self.sources.retain(|saved| !replaces(&source, saved));
        self.sources.push(source);
    }

    fn is_picked(&self) -> bool {
        self.sources.iter().any(AudioSource::is_native)
    }
}

/// Whether hearing both would mean hearing the same twice: an application is
/// a part of the system audio, and the default device is one of the devices.
fn replaces(new: &AudioSource, old: &AudioSource) -> bool {
    match new.kind {
        DeviceKind::Application => *old == AudioSource::default_of(DeviceKind::Output),
        // Those saved on another system stay for when the config is back there.
        kind => old.kind == kind && old.is_native() && old.is_default() != new.is_default(),
    }
}

impl Default for SettingsAudio {
    fn default() -> Self {
        Self {
            sources: Vec::new(),
            hangover_chunks: 15,
            vad_threshold: 500,
        }
    }
}
