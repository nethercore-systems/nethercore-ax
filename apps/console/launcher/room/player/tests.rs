use super::*;
use std::{fs, sync::mpsc};

#[test]
fn transferred_invite_waits_for_connect() {
    use std::{env, process::Command};
    const CHILD: &str = "AX_TEST_JOIN";
    if env::var_os(CHILD).is_some() {
        // The Rust test harness owns stdout. Use the other anonymous
        // output pipe for the same receiver, with no window or device.
        let budgets = crate::Budgets::new(32 << 20);
        let mut menu = Launcher::new(&budgets).unwrap();
        menu.stage_invite(&mut io::stderr()).unwrap();
        menu.open_profile(None, true);
        assert!(menu.button("lan_connect").is_some());
        assert!(!menu.poll() && !menu.waiting && menu.lobby.task.is_none());
        menu.click("lan_leave", None);
        menu.click("lan_find", None);
        assert!(menu.lobby.guest.as_ref().unwrap().code() == Invite::example().code());
        assert!(menu.pending.is_none() && menu.connection.is_none());
        return;
    }
    let mut child = Command::new(env::current_exe().unwrap())
        .args([
            "--exact",
            "launcher::room::player::tests::transferred_invite_waits_for_connect",
        ])
        .env(CHILD, "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let result = exchange(
        child.stderr.as_mut().unwrap(),
        child.stdin.as_mut().unwrap(),
        &Invite::example(),
        &Stop::default(),
        || true,
    );
    drop(child.stdin.take());
    let status = child.wait().unwrap();
    assert_eq!(result, Ok(()));
    assert!(status.success());
}

#[test]
fn only_an_invited_standalone_guest_can_confirm_the_complete_tag() {
    let root = tempfile::tempdir().unwrap();
    let budgets = crate::Budgets::new(32 << 20);
    let mut menu = Launcher::new(&budgets).unwrap();
    menu.lobby.page = Page::Join;
    menu.open_profile(Some(root.path().into()), false);
    menu.lobby.guest = Some(Invite::example());
    let tag = format!("dev-{}-{}-{}", "a".repeat(40), u64::MAX, u64::MAX);
    assert!(menu.button("lan_tag").is_none());
    assert_eq!(menu.choose_player(tag.clone()), Err(TAG));
    menu.open_profile(Some(root.path().into()), true);
    menu.lobby.guest = None;
    assert!(menu.button("lan_tag").is_none());
    assert_eq!(menu.choose_player(tag.clone()), Err(TAG));
    menu.lobby.guest = Some(Invite::example());
    assert_eq!(menu.choose_player(format!("release/{tag}")), Err(TAG));
    assert!(menu.button("lan_tag").is_some() && menu.button("lan_player").is_none());
    assert!(menu.open_player(|_, _| panic!("no confirmation")).is_err());
    for cancel in ["Enter", "Escape", "mouse"] {
        menu.choose_player(tag.clone()).unwrap();
        assert!(menu.shows(&tag[..44]) && menu.shows(&tag[44..]) && menu.shows("GitHub"));
        assert!(menu.button("lan_player").is_some() && menu.button("lan_connect").is_none());
        let rows = menu.dispatch("paint", [-1.; 2]).unwrap().1.unwrap();
        for row in rows.sequence_values::<mlua::Table>() {
            let row = row.unwrap();
            let label = row.get::<String>(5).unwrap();
            let size = row.get::<Option<usize>>("size").unwrap().unwrap_or(8);
            assert!(label.len() * size + 16 <= row.get::<usize>(3).unwrap());
        }
        let (_quads, _charge) = menu.paint(&budgets).unwrap();
        if cancel == "mouse" {
            menu.click("lan_stop", None);
        } else {
            let action = menu.dispatch(cancel, [-1.; 2]).unwrap().0;
            assert!(
                matches!(action, mlua::Value::String(s) if s.as_bytes().as_ref() == b"lan_stop")
            );
            menu.lobby(b"stop").unwrap();
        }
        assert!(menu.button("lan_connect").is_some());
        assert!(menu.lobby.guest.as_ref().unwrap().code() == Invite::example().code());
        assert!(!menu.waiting && menu.lobby.task.is_none() && menu.connection.is_none());
    }
    // None of these failures can connect or select another release.
    let (event, wake) = mpsc::channel();
    menu.set_room_wake(move || {
        let _ = event.send(());
    });
    for (error, expected) in [
        (Error::Network, "connection"),
        (Error::Unavailable, "unavailable"),
        (Error::Unverified, "Cannot verify"),
        (Error::Changed, "Saved player changed"),
    ] {
        menu.choose_player(tag.clone()).unwrap();
        let action = menu.dispatch("Up", [-1.; 2]).unwrap().0;
        assert!(action.is_nil());
        let action = menu.dispatch("Enter", [-1.; 2]).unwrap().0;
        assert!(matches!(action, mlua::Value::String(s) if s.as_bytes().as_ref() == b"lan_player"));
        menu.open_player(move |_, _| Err(error)).unwrap();
        wake.recv_timeout(TIMEOUT).unwrap();
        assert!(!menu.poll() && !menu.waiting && menu.shows(expected));
        assert!(menu.lobby.guest.is_some() && menu.connection.is_none());
    }
}

#[test]
#[ignore = "AX_PLAYER_CONTROL holds the public standalone ZIP and receipts for f5f084ba"]
fn historical_player_rechecks_offline_and_receives_no_invite() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Players");
    let player = Player::historical(&root, false).unwrap();
    let path = std::path::PathBuf::from(player.command().get_program());
    let hash = crate::launch::file_hash(File::open(&path).unwrap()).unwrap();
    assert_eq!(
        format!("{hash:x}"),
        "d684fa43663cd57493d87983d536a9ea499aeade24c98f6432200ae09e47db21"
    );
    let budgets = crate::Budgets::new(32 << 20);
    let mut menu = Launcher::new(&budgets).unwrap();
    menu.open_profile(Some(temp.path().into()), true);
    menu.lobby.guest = Some(Invite::example());
    menu.lobby.page = Page::Join;
    let (event, wake) = mpsc::channel();
    menu.set_room_wake(move || {
        let _ = event.send(());
    });
    menu.choose_player(Player::HISTORICAL_TAG.into()).unwrap();
    menu.open_player(move |tag, _| {
        assert_eq!(tag, Player::HISTORICAL_TAG);
        Ok(player)
    })
    .unwrap();
    while menu.waiting {
        wake.recv_timeout(TIMEOUT).unwrap();
        assert!(!menu.poll());
    }
    assert!(menu.shows(MANUAL) && menu.lobby.guest.is_some());
    // A saved copy was found. Close the dialog before the event loop can
    // reply to the queued launch request.
    let saved = Player::historical(&root, true).unwrap();
    menu.choose_player(Player::HISTORICAL_TAG.into()).unwrap();
    menu.open_player(move |_, _| Ok(saved)).unwrap();
    wake.recv_timeout(TIMEOUT).unwrap();
    menu.click("lan_stop", None);
    wake.recv_timeout(TIMEOUT).unwrap();
    assert!(!menu.poll() && !menu.waiting && menu.message.is_empty());
    assert!(menu.lobby.guest.is_some() && menu.button("lan_connect").is_some());
    fs::write(&path, b"changed").unwrap();
    assert!(matches!(
        Player::historical(&root, true),
        Err(Error::Changed)
    ));
    assert_eq!(fs::read(path).unwrap(), b"changed");
}
