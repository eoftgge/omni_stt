use super::*;

fn processes(list: &[(u32, u32, &str)]) -> Processes {
    Processes::new(
        list.iter()
            .map(|&(id, parent, name)| Process {
                id,
                parent,
                name: name.to_owned(),
            })
            .collect(),
    )
}

#[test]
fn the_root_is_the_first_process_of_the_application() {
    let all = processes(&[
        (30, 20, "Discord.exe"),
        (10, 1, "explorer.exe"),
        (20, 10, "Discord.exe"),
        (40, 20, "Discord.exe"),
    ]);

    assert_eq!(all.root("discord.exe", &[40]), Some(20));
    assert_eq!(all.root("discord.exe", &[]), Some(20));
    assert_eq!(all.root("spotify.exe", &[40]), None);
}

#[test]
fn of_two_copies_the_playing_one_is_taken() {
    let all = processes(&[
        (20, 10, "vlc.exe"),
        (30, 10, "vlc.exe"),
        (31, 30, "helper.exe"),
    ]);

    assert_eq!(all.root("vlc.exe", &[31]), Some(30));
}

#[test]
fn an_embedded_browser_counts_as_the_application_around_it() {
    let all = processes(&[
        (20, 10, "ms-teams.exe"),
        (21, 20, "msedgewebview2.exe"),
        (22, 21, "msedgewebview2.exe"),
    ]);

    assert_eq!(all.application(22), Some("ms-teams.exe"));
    assert_eq!(all.root("ms-teams.exe", &[22]), Some(20));
}

#[test]
fn a_loop_of_reused_ids_does_not_hang() {
    let all = processes(&[(1, 2, EMBEDDED), (2, 1, EMBEDDED), (3, 3, EMBEDDED)]);

    assert_eq!(all.application(1), None);
    assert_eq!(all.application(3), None);
}

#[test]
fn a_reused_id_is_not_the_same_application() {
    let all = processes(&[(20, 10, "notepad.exe")]);

    assert!(all.is_running(20, "Notepad.exe"));
    assert!(!all.is_running(20, "Discord.exe"));
    assert!(!all.is_running(21, "notepad.exe"));
}
