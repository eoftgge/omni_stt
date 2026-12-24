#[cfg(test)]
mod tests;

use crate::audio::apps;
use crate::errors::OmniSttErrors;
use cpal::traits::{DeviceTrait, HostTrait};
use cpal::{BufferSize, Device, DeviceId, StreamConfig};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::str::FromStr;

const APP_PREFIX: &str = "app:";
const DEFAULT_ID: &str = "default";

/// One entry of the user's selection, as it is stored in `omni.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct AudioSource {
    pub kind: DeviceKind,
    pub id: SettingDeviceId,
}

impl AudioSource {
    /// Whatever device of this kind the system is set to use.
    pub fn default_of(kind: DeviceKind) -> Self {
        Self {
            kind,
            id: SettingDeviceId::Default,
        }
    }

    pub fn is_default(&self) -> bool {
        self.id == SettingDeviceId::Default
    }

    pub fn application(name: &str) -> Self {
        Self {
            kind: DeviceKind::Application,
            id: SettingDeviceId::App(name.to_owned()),
        }
    }

    /// False for a source saved on another system; see [`SettingDeviceId`].
    pub fn is_native(&self) -> bool {
        match self.id {
            SettingDeviceId::Native(_) | SettingDeviceId::Default => true,
            SettingDeviceId::App(_) => apps::is_supported(),
            SettingDeviceId::Foreign(_) => false,
        }
    }
}

/// Which side of a device the audio is taken from.
///
/// The first two are opened with `build_input_stream` — an output device is captured
/// through a loopback, an input device is an ordinary microphone. The kind
/// decides only two things: which config the device is asked for, and which
/// of the host's two lists it came from.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Hash)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    #[default]
    Output,
    Input,
    /// One application, whatever device it plays through. See `apps`.
    Application,
}

impl DeviceKind {
    pub const DEVICES: [Self; 2] = [Self::Output, Self::Input];

    pub fn label(self) -> &'static str {
        match self {
            Self::Output => "System audio",
            Self::Input => "Microphone",
            Self::Application => "Applications",
        }
    }
}

pub struct MappableAvailableDevices {
    host: cpal::Host,
    devices: Vec<AvailableDevice>,
    /// Listed when first asked for: only the settings window needs it.
    apps: Option<Vec<String>>,
}

/// Where the sound comes from.
#[derive(Clone)]
pub enum Origin {
    Device(Device),
    App(String),
}

#[derive(Clone)]
pub struct AvailableDevice {
    inner: Origin,
    name: String,
    id: SettingDeviceId,
    kind: DeviceKind,
    /// The side it is opened from. Differs from `kind` only on Linux, where
    /// the system audio is an input.
    side: DeviceKind,
}

/// A device id as `omni.toml` stores it.
///
/// The text names the audio host (`wasapi:…`, `coreaudio:…`), and cpal only
/// knows the hosts of the system it was built for. A config carried on a USB
/// stick between Windows and a Mac holds ids from both. Ids from the other
/// system are kept as text: they never match a device here, and are written
/// back untouched, so they work again once the stick is back.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SettingDeviceId {
    Native(DeviceId),
    /// Stored as `default`.
    Default,
    /// The executable of an application, stored as `app:Discord.exe`.
    App(String),
    Foreign(String),
}

impl AvailableDevice {
    pub fn new(device: Device, kind: DeviceKind) -> Option<Self> {
        let id = device.id().ok()?;
        let desc = device.description().ok()?;
        Some(Self {
            inner: Origin::Device(device),
            id: SettingDeviceId::Native(id),
            name: desc.name().into(),
            kind,
            side: kind,
        })
    }

    /// Running or not: the capture waits for it.
    fn application(name: &str) -> Self {
        Self {
            inner: Origin::App(name.to_owned()),
            id: SettingDeviceId::App(name.to_owned()),
            name: apps::title(name).to_owned(),
            kind: DeviceKind::Application,
            side: DeviceKind::Application,
        }
    }

    /// The same device, but found by being the default one, now and whenever
    /// it has to be opened again.
    fn into_default_of(self, kind: DeviceKind) -> Self {
        Self {
            id: SettingDeviceId::Default,
            kind,
            ..self
        }
    }

    pub fn from_host(host: &cpal::Host, kind: DeviceKind) -> Option<Self> {
        let device = match kind {
            DeviceKind::Output => host.default_output_device()?,
            DeviceKind::Input => host.default_input_device()?,
            DeviceKind::Application => return None,
        };
        Self::new(device, kind)
    }

    /// The capture configuration for this device.
    ///
    /// Asking the wrong side fails — `default_input_config` errors on a pair
    /// of speakers, `default_output_config` on a microphone — so the kind has
    /// to choose. This is the only place in the pipeline where the difference
    /// exists; everything downstream sees one `StreamConfig`.
    pub fn stream_config(&self) -> Result<StreamConfig, OmniSttErrors> {
        let device = match &self.inner {
            Origin::Device(device) => device,
            Origin::App(_) => {
                return Ok(StreamConfig {
                    channels: apps::CHANNELS,
                    sample_rate: apps::SAMPLE_RATE,
                    buffer_size: BufferSize::Default,
                });
            }
        };
        let supported = match self.side {
            DeviceKind::Input => device.default_input_config()?,
            _ => device.default_output_config()?,
        };
        Ok(supported.config())
    }

    /// The entry that would select this device in `omni.toml`.
    pub fn source(&self) -> AudioSource {
        AudioSource {
            kind: self.kind,
            id: self.id.clone(),
        }
    }

    pub fn into_inner(self) -> Origin {
        self.inner
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn id(&self) -> &SettingDeviceId {
        &self.id
    }

    pub fn kind(&self) -> DeviceKind {
        self.kind
    }
}

impl MappableAvailableDevices {
    pub fn from_host(host: cpal::Host) -> Self {
        let devices = Self::enumerate(&host);
        Self {
            host,
            devices,
            apps: None,
        }
    }

    pub fn refresh(&mut self) {
        self.devices = Self::enumerate(&self.host);
        self.apps = None;
    }

    /// Applications to offer, by the names of their executables.
    pub fn apps(&mut self) -> &[String] {
        self.apps.get_or_insert_with(apps::playing)
    }

    pub fn from_default_host() -> Self {
        let host = cpal::default_host();
        Self::from_host(host)
    }

    /// Keyed by the pair, never by the id alone.
    ///
    /// `HostTrait::input_devices` and `output_devices` filter the same device
    /// list by `supports_input` / `supports_output`, so a headset lands in
    /// both — with the same `DeviceId`, because the id belongs to the device
    /// and not to a direction. Matching on the id alone would silently return
    /// whichever side happened to be enumerated first.
    pub fn get(&self, kind: DeviceKind, id: &SettingDeviceId) -> Option<AvailableDevice> {
        if let SettingDeviceId::App(name) = id {
            return apps::is_supported().then(|| AvailableDevice::application(name));
        }
        if *id == SettingDeviceId::Default {
            return self.default_device(kind);
        }
        self.devices
            .iter()
            .find(|d| d.kind() == kind && d.id() == id)
            .cloned()
    }

    /// Turns the saved selection into devices to open.
    ///
    /// An empty selection means the default output device: that keeps the
    /// behaviour of every version before this one, and gives a fresh install
    /// something to listen to without any setup at all. So does a selection
    /// made entirely on another system.
    ///
    /// An entry whose device has since disappeared is reported and skipped
    /// rather than failing the start — one unplugged microphone must not take
    /// the other sources down with it.
    pub fn resolve(&self, sources: &[AudioSource]) -> Vec<AvailableDevice> {
        if !sources.iter().any(AudioSource::is_native) {
            return self
                .default_device(DeviceKind::Output)
                .into_iter()
                .collect();
        }

        sources
            .iter()
            .filter(|source| source.is_native())
            .filter_map(|source| {
                let found = self.get(source.kind, &source.id);
                if found.is_none() {
                    tracing::warn!("A saved {:?} source is gone, skipping it", source.kind);
                }
                found
            })
            .collect()
    }

    fn default_device(&self, kind: DeviceKind) -> Option<AvailableDevice> {
        let device = match kind {
            DeviceKind::Output => self.default_system_audio(),
            _ => AvailableDevice::from_host(&self.host, kind),
        };
        device.map(|device| device.into_default_of(kind))
    }

    fn default_system_audio(&self) -> Option<AvailableDevice> {
        // On Windows (WASAPI) an output device can be opened directly as a
        // loopback input stream. On Linux (ALSA), `build_input_stream` fails on
        // output devices, so prefer a PulseAudio/PipeWire monitor source if
        // present and fall back to the default input device.
        #[cfg(target_os = "linux")]
        {
            self.iter(DeviceKind::Input)
                .find(|d| d.name().to_ascii_lowercase().contains("monitor"))
                .cloned()
                .or_else(|| AvailableDevice::from_host(&self.host, DeviceKind::Input))
        }
        #[cfg(not(target_os = "linux"))]
        {
            AvailableDevice::from_host(&self.host, DeviceKind::Output)
        }
    }

    pub fn iter(&self, kind: DeviceKind) -> impl Iterator<Item = &AvailableDevice> {
        self.devices.iter().filter(move |d| d.kind() == kind)
    }

    fn enumerate(host: &cpal::Host) -> Vec<AvailableDevice> {
        let outputs = host
            .output_devices()
            .into_iter()
            .flatten()
            .filter_map(|device| AvailableDevice::new(device, DeviceKind::Output));

        let inputs = host
            .input_devices()
            .into_iter()
            .flatten()
            .filter_map(|device| AvailableDevice::new(device, DeviceKind::Input));

        outputs.chain(inputs).collect()
    }
}

impl SettingDeviceId {
    pub fn new(id: DeviceId) -> Self {
        Self::Native(id)
    }

    /// `None` for anything but a device of this system.
    pub fn inner(&self) -> Option<&DeviceId> {
        match self {
            Self::Native(id) => Some(id),
            Self::Default | Self::App(_) | Self::Foreign(_) => None,
        }
    }
}

impl serde::Serialize for SettingDeviceId {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match self {
            Self::Native(id) => id.to_string().serialize(serializer),
            Self::Default => DEFAULT_ID.serialize(serializer),
            Self::App(name) => format!("{APP_PREFIX}{name}").serialize(serializer),
            Self::Foreign(text) => text.serialize(serializer),
        }
    }
}

impl<'de> serde::Deserialize<'de> for SettingDeviceId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        // Never an error: one id from another system used to reset the whole
        // config to defaults, API key included.
        let text = String::deserialize(deserializer)?;
        if text == DEFAULT_ID {
            return Ok(Self::Default);
        }
        if let Some(name) = text.strip_prefix(APP_PREFIX) {
            return Ok(Self::App(name.to_owned()));
        }
        Ok(match DeviceId::from_str(&text) {
            Ok(id) => Self::Native(id),
            Err(e) => {
                tracing::debug!("Keeping a device id from another system: {e}");
                Self::Foreign(text)
            }
        })
    }
}
