use super::*;
use crate::audio::device::SettingDeviceId;

fn settings(sources: &[AudioSource]) -> SettingsAudio {
    SettingsAudio {
        sources: sources.to_vec(),
        ..Default::default()
    }
}

fn speakers() -> AudioSource {
    AudioSource::default_of(DeviceKind::Output)
}

fn microphone() -> AudioSource {
    AudioSource::default_of(DeviceKind::Input)
}

fn device(kind: DeviceKind) -> AudioSource {
    // Any host this system knows will do, the device need not exist.
    let host = format!("{:?}", cpal::default_host().id()).to_lowercase();
    let id = format!("{host}:some device").parse().unwrap();
    AudioSource {
        kind,
        id: SettingDeviceId::Native(id),
    }
}

fn foreign(kind: DeviceKind) -> AudioSource {
    AudioSource {
        kind,
        id: SettingDeviceId::Foreign("nosuchhost:speakers".into()),
    }
}

#[test]
fn system_audio_is_ticked_until_something_else_is() {
    let mut audio = settings(&[foreign(DeviceKind::Output)]);
    assert!(audio.is_ticked(&speakers()));

    // Unticking the only one changes nothing.
    audio.toggle(speakers());
    assert!(audio.is_ticked(&speakers()));

    audio.toggle(device(DeviceKind::Output));
    assert!(!audio.is_ticked(&speakers()));

    audio.toggle(device(DeviceKind::Output));
    assert!(audio.is_ticked(&speakers()));
    assert!(audio.sources == [foreign(DeviceKind::Output)]);
}

#[test]
#[cfg(not(target_os = "linux"))]
fn a_microphone_joins_the_system_audio() {
    let mut audio = settings(&[]);

    audio.toggle(microphone());
    assert!(audio.sources == [speakers(), microphone()]);

    audio.toggle(speakers());
    assert!(audio.sources == [microphone()]);
}

#[test]
fn an_application_replaces_the_system_audio_but_not_the_microphone() {
    let app = AudioSource::application("Discord.exe");
    let mut audio = settings(&[speakers(), microphone()]);

    audio.toggle(app.clone());

    assert!(audio.sources == [microphone(), app]);
}

#[test]
fn the_default_device_and_a_chosen_one_replace_each_other() {
    let mut audio = settings(&[
        foreign(DeviceKind::Input),
        device(DeviceKind::Input),
        device(DeviceKind::Output),
    ]);

    audio.toggle(microphone());
    assert!(
        audio.sources
            == [
                foreign(DeviceKind::Input),
                device(DeviceKind::Output),
                microphone()
            ]
    );

    audio.toggle(device(DeviceKind::Input));
    assert!(!audio.is_ticked(&microphone()));
}
