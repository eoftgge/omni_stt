use super::*;

#[test]
fn a_source_from_another_system_survives_a_round_trip() {
    let saved = "kind = \"output\"\nid = \"nosuchhost:speakers\"\n";

    let source: AudioSource = toml::from_str(saved).unwrap();
    assert!(!source.is_native());
    assert_eq!(toml::to_string(&source).unwrap(), saved);
}

#[test]
fn an_application_is_stored_by_its_name() {
    let source = AudioSource::application("Discord.exe");
    let saved = "kind = \"application\"\nid = \"app:Discord.exe\"\n";

    assert_eq!(toml::to_string(&source).unwrap(), saved);
    assert!(toml::from_str::<AudioSource>(saved).unwrap() == source);
    assert_eq!(source.is_native(), apps::is_supported());
}

#[test]
fn an_application_is_known_without_its_extension() {
    assert_eq!(apps::title("Discord.exe"), "Discord");
    assert_eq!(apps::title("GAME.EXE"), "GAME");
    assert_eq!(apps::title("Игра"), "Игра");
    assert_eq!(apps::title(".ex"), ".ex");
}

#[test]
fn the_default_device_is_stored_by_that_word() {
    let source = AudioSource::default_of(DeviceKind::Input);
    let saved = "kind = \"input\"\nid = \"default\"\n";

    assert_eq!(toml::to_string(&source).unwrap(), saved);
    assert!(toml::from_str::<AudioSource>(saved).unwrap() == source);
    assert!(source.is_native());
}
