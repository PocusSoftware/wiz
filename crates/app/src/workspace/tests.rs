//! Split layout rules, and UI flows driven headless through gpui's test platform.

use std::sync::MutexGuard;

use gpui::{TestAppContext, VisualTestContext, size};
use wiz_core::config::Settings;

use super::split::{Dir, grid_layout, layout, place, without};
use super::*;

#[test]
fn split_layout_fits_the_window() {
    // Big window: 2 side by side, then a 2x2 grid that keeps earlier panes in place.
    assert_eq!(layout(2, 1400., 800.), Some(vec![vec![0], vec![1]]));
    assert_eq!(layout(3, 1400., 800.), Some(vec![vec![0, 2], vec![1]]));
    assert_eq!(layout(4, 1400., 800.), Some(vec![vec![0, 2], vec![1, 3]]));
    // Wide and short: no room for rows, so columns.
    assert_eq!(
        layout(4, 1400., 250.),
        Some(vec![vec![0], vec![1], vec![2], vec![3]])
    );
    // Narrow and tall: stacked.
    assert_eq!(layout(2, 500., 800.), Some(vec![vec![0, 1]]));
    // Too small for more.
    assert_eq!(layout(2, 500., 250.), None);
    assert_eq!(layout(4, 900., 250.), None);
    assert_eq!(layout(1, 100., 100.), Some(vec![vec![0]]));
    // More than four panes grow the grid.
    assert_eq!(
        layout(6, 1400., 800.),
        Some(vec![vec![0, 3], vec![1, 4], vec![2, 5]])
    );
    assert_eq!(grid_layout(5), vec![vec![0, 3], vec![1, 4], vec![2]]);
}

#[test]
fn directional_splits_place_the_new_pane_beside_its_anchor() {
    let one = vec![vec![0]];
    assert_eq!(place(one.clone(), 0, Dir::Right, 1), vec![vec![0], vec![1]]);
    assert_eq!(place(one.clone(), 0, Dir::Left, 1), vec![vec![1], vec![0]]);
    assert_eq!(place(one.clone(), 0, Dir::Down, 1), vec![vec![0, 1]]);
    assert_eq!(place(one, 0, Dir::Up, 1), vec![vec![1, 0]]);
    let grid = vec![vec![0, 2], vec![1]];
    assert_eq!(
        place(grid.clone(), 2, Dir::Right, 3),
        vec![vec![0, 2], vec![3], vec![1]]
    );
    assert_eq!(
        place(grid.clone(), 1, Dir::Up, 3),
        vec![vec![0, 2], vec![3, 1]]
    );
    assert_eq!(
        place(grid.clone(), 9, Dir::Up, 3),
        vec![vec![0, 2], vec![1], vec![3]]
    );
    assert_eq!(without(grid.clone(), 0), vec![vec![1], vec![0]]);
    assert_eq!(without(grid, 1), vec![vec![0, 1]]);
}

fn setup() -> (MutexGuard<'static, ()>, tempfile::TempDir) {
    let config = crate::testing::temp_config();
    secrets::lock();
    crate::prefs::init(Settings {
        secret_store: Some("file".into()),
        ..Settings::default()
    });
    crate::testing::open_secrets();
    config
}

fn docker() -> bool {
    std::env::var("WIZ_DOCKER_TESTS").is_ok()
}

fn docker_setup() -> Option<(MutexGuard<'static, ()>, tempfile::TempDir)> {
    docker().then(setup)
}

fn open_root(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.executor().allow_parking();
    let (root, cx) = cx.add_window_view(Workspace::new);
    cx.simulate_resize(size(px(1400.), px(900.)));
    cx.update(|w, cx| {
        let h = root.focus_handle(cx);
        w.focus(&h, cx);
    });
    cx.run_until_parked();
    (root, cx)
}

/// Type text into the focused input, one key at a time. No spaces or dashes.
fn type_text(cx: &mut VisualTestContext, text: &str) {
    let keys: Vec<String> = text.chars().map(|c| format!("{c}->{c}")).collect();
    cx.simulate_keystrokes(&keys.join(" "));
}

/// Pump the UI until `done` holds, answering host key prompts with "trust".
fn wait(
    cx: &mut VisualTestContext,
    root: &Entity<Workspace>,
    what: &str,
    done: impl Fn(&Workspace, &App) -> bool,
) {
    for _ in 0..400 {
        cx.run_until_parked();
        root.update(cx, |r, cx| {
            if let Some(t) = r.trust.pop_front() {
                let _ = t.reply.send(true);
                cx.notify();
            }
        });
        if root.read_with(cx, |r, cx| done(r, cx)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let status = status(root, cx);
    panic!("timed out waiting for {what} (status: {status:?})");
}

fn status(root: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    root.read_with(cx, |r, _| {
        r.status
            .as_ref()
            .map(|s| s.message.to_string())
            .unwrap_or_default()
    })
}

fn test_host(user: &str) -> Host {
    Host::new("test", "127.0.0.1", 2222, user, AuthMethod::Password)
}

#[gpui::test]
fn quick_connect_dialog_validates_input(cx: &mut TestAppContext) {
    let _g = setup();
    let (root, cx) = open_root(cx);
    cx.dispatch_action(QuickConnect);
    assert!(root.read_with(cx, |r, _| matches!(r.overlay, Some(Overlay::Quick(_)))));
    // Enter with nothing typed: the dialog stays and nothing connects.
    cx.simulate_keystrokes("enter");
    assert!(
        root.read_with(cx, |r, _| matches!(r.overlay, Some(Overlay::Quick(_)))
            && r.pending.is_empty())
    );
    // Target but no password.
    type_text(cx, "tester@127.0.0.1:2222");
    cx.simulate_keystrokes("enter");
    assert!(
        root.read_with(cx, |r, _| matches!(r.overlay, Some(Overlay::Quick(_)))
            && r.pending.is_empty())
    );
    // Escape closes it.
    cx.simulate_keystrokes("escape");
    assert!(root.read_with(cx, |r, _| !matches!(r.overlay, Some(Overlay::Quick(_)))));
}

#[gpui::test]
fn a_second_dialog_does_not_cover_the_first(cx: &mut TestAppContext) {
    let _g = setup();
    let (root, cx) = open_root(cx);
    cx.dispatch_action(QuickConnect);
    assert!(root.read_with(cx, |r, _| matches!(r.overlay, Some(Overlay::Quick(_)))));
    cx.dispatch_action(NewHost);
    assert!(
        root.read_with(cx, |r, _| matches!(r.overlay, Some(Overlay::Quick(_)))
            && r.after_unlock.is_none())
    );
    cx.simulate_keystrokes("escape");
    assert!(root.read_with(cx, |r, _| r.overlay.is_none()));
}

#[gpui::test]
fn snippets_need_a_terminal_in_front(cx: &mut TestAppContext) {
    let _g = setup();
    let (root, cx) = open_root(cx);
    cx.dispatch_action(Snippets);
    assert!(
        root.read_with(cx, |r, _| !matches!(r.overlay, Some(Overlay::Snippets(_)))
            && r.status.is_some())
    );
}

#[gpui::test]
fn close_all_ends_the_sessions_that_block_quitting(cx: &mut TestAppContext) {
    let Some(_g) = docker_setup() else { return };
    let (root, cx) = open_root(cx);
    cx.dispatch_action(QuickConnect);
    type_text(cx, "tester@127.0.0.1:2222");
    cx.simulate_keystrokes("tab");
    type_text(cx, "hunter2");
    cx.simulate_keystrokes("enter");
    wait(cx, &root, "the quick connect shell", |r, _| {
        r.active_terminal().is_some()
    });
    root.update_in(cx, Workspace::request_quit);
    assert_eq!(root.read_with(cx, |r, _| r.quit_notice), Some(1));
    root.update(cx, Workspace::close_all_and_quit);
    root.update(cx, |r, cx| {
        assert!(r.quit_notice.is_none() && r.tabs.is_empty());
        assert_eq!(r.open_sessions(cx), 0);
    });
}

#[gpui::test]
fn quick_connect_opens_shell_then_split_grid(cx: &mut TestAppContext) {
    let Some(_g) = docker_setup() else { return };
    let (root, cx) = open_root(cx);
    cx.dispatch_action(QuickConnect);
    type_text(cx, "tester@127.0.0.1:2222");
    cx.simulate_keystrokes("tab");
    type_text(cx, "hunter2");
    cx.simulate_keystrokes("enter");
    assert!(root.read_with(cx, |r, _| !matches!(r.overlay, Some(Overlay::Quick(_)))));
    wait(cx, &root, "the quick connect shell", |r, _| {
        r.active_terminal().is_some()
    });
    root.read_with(cx, |r, _| {
        // Kept in memory for reconnects, never saved.
        assert!(r.quick.contains_key("tester@127.0.0.1:2222"));
        assert!(r.cfg.hosts.is_empty());
    });
    assert!(!wiz_core::config_dir().unwrap().join("hosts.toml").exists());

    cx.dispatch_action(SplitPane);
    wait(cx, &root, "a split pane", |r, _| {
        r.active_terminal().is_some_and(|t| t.panes.len() == 2)
    });
    root.read_with(cx, |r, _| {
        let t = r.active_terminal().unwrap();
        assert_eq!(t.cols[1].target, 0.5);
        assert!(t.cols[1].value < 0.5, "{:?}", t.cols);
    });
    // Split twice more: a 2x2 grid.
    for n in 3..=4 {
        cx.dispatch_action(SplitPane);
        wait(cx, &root, "a split pane", |r, _| {
            r.active_terminal().is_some_and(|t| t.panes.len() == n)
        });
    }
    cx.run_until_parked();
    root.read_with(cx, |r, _| {
        let t = r.active_terminal().unwrap();
        assert_eq!(t.layout, vec![vec![0, 2], vec![1, 3]]);
        assert_eq!(t.cols.len(), 2);
    });
    // Dragging a pane's header onto another swaps the two; the dragged one keeps focus.
    let ids = |cx: &mut VisualTestContext| {
        root.read_with(cx, |r, _| {
            r.active_terminal()
                .unwrap()
                .panes
                .iter()
                .map(|p| p.shell().unwrap().view.entity_id())
                .collect::<Vec<_>>()
        })
    };
    let before = ids(cx);
    root.update_in(cx, |r, w, cx| r.swap_panes(r.active, 0, 3, w, cx));
    let after = ids(cx);
    assert_eq!((after[0], after[3]), (before[3], before[0]));
    assert_eq!(
        root.read_with(cx, |r, _| r.active_terminal().unwrap().focused),
        3
    );
    // The pane shortcuts go round in pane order.
    cx.dispatch_action(NextPane);
    assert_eq!(
        root.read_with(cx, |r, _| r.active_terminal().unwrap().focused),
        0
    );
    cx.dispatch_action(PrevPane);
    assert_eq!(
        root.read_with(cx, |r, _| r.active_terminal().unwrap().focused),
        3
    );

    // A fifth is refused.
    cx.dispatch_action(SplitPane);
    cx.run_until_parked();
    assert!(status(&root, cx).contains("at most 4"));

    // Drag the column divider right, and the right column's row divider up.
    root.update_in(cx, |r, w, cx| {
        r.pane_drag = Some(PaneDrag {
            divider: Divider::Col(0),
            last: px(700.),
        });
        r.drag_divider(gpui::point(px(840.), px(0.)), w, cx);
        r.pane_drag = Some(PaneDrag {
            divider: Divider::Row { col: 1, n: 0 },
            last: px(400.),
        });
        r.drag_divider(gpui::point(px(0.), px(300.)), w, cx);
        r.pane_drag = None;
        let t = r.active_terminal().unwrap();
        let shares = |s: &[Spring]| s.iter().map(|s| s.target).collect::<Vec<_>>();
        let (cols, rows) = (shares(&t.cols), shares(&t.rows[1]));
        assert!((cols[0] - 0.6).abs() < 0.01, "{cols:?}");
        assert!((cols.iter().sum::<f32>() - 1.).abs() < 1e-4);
        assert!(rows[0] < 0.45, "{rows:?}");
        assert!((rows.iter().sum::<f32>() - 1.).abs() < 1e-4);
        assert_eq!(shares(&t.rows[0]), vec![0.5, 0.5]);
    });

    // A short wide window puts the 4 side by side; a tiny one keeps all 4 in the grid.
    cx.simulate_resize(size(px(1400.), px(250.)));
    cx.run_until_parked();
    root.read_with(cx, |r, _| {
        assert_eq!(r.active_terminal().unwrap().layout.len(), 4);
    });
    cx.simulate_resize(size(px(600.), px(250.)));
    cx.run_until_parked();
    root.read_with(cx, |r, _| {
        let t = r.active_terminal().unwrap();
        assert_eq!(t.layout, grid_layout(4));
        assert_eq!(t.panes.len(), 4);
    });

    // Back to one pane in a small window: splitting is refused for size.
    for _ in 0..3 {
        root.update_in(cx, |r, w, cx| r.do_close(r.active, Some(1), w, cx));
    }
    cx.simulate_resize(size(px(500.), px(250.)));
    cx.run_until_parked();
    cx.dispatch_action(SplitPane);
    cx.run_until_parked();
    assert!(status(&root, cx).contains("too small"));
    root.read_with(cx, |r, _| {
        assert_eq!(r.active_terminal().unwrap().panes.len(), 1)
    });
}

#[gpui::test]
fn secrets_file_unlock_lock_change_and_switch(cx: &mut TestAppContext) {
    let _g = setup();
    // An older Wiz's plaintext host list, and no secrets file yet to keep the key in.
    secrets::lock();
    let dir = wiz_core::config_dir().unwrap();
    std::fs::remove_file(dir.join("secrets.toml")).unwrap();
    let legacy = dir.join("hosts.toml");
    std::fs::write(
        &legacy,
        "[[host]]\nname = \"test\"\nhost = \"127.0.0.1\"\nport = 2222\nuser = \"tester\"\n\n[host.auth]\ntype = \"password\"\n",
    )
    .unwrap();
    let others = [
        (
            "snippets.toml",
            "[[snippet]]\nname = \"Disk\"\ncommand = \"df -h\"\n",
        ),
        (
            "known_hosts",
            "[127.0.0.1]:2222 ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAICkaoUjGg2CaG300B1xs1rNSxHnhuRp64WA9JOvEdD7W\n",
        ),
        ("rdp_known_hosts", "[127.0.0.1]:3389 SHA256:abc\n"),
        ("restore.json", "{}"),
    ];
    for (f, text) in others {
        std::fs::write(dir.join(f), text).unwrap();
    }
    let host = test_host("tester");
    assert_eq!(secrets::store(), Store::File);
    let (root, cx) = open_root(cx);

    // The hosts can't be read yet: launch asks for a new master password, the list stays
    // empty, and nothing can be saved over the old file.
    assert!(
        root.read_with(cx, |r, _| matches!(r.overlay, Some(Overlay::Unlock(_)))
            && matches!(r.hosts_state, HostsState::Locked)
            && r.cfg.hosts.is_empty())
    );
    root.update(cx, |r, cx| r.save_config(cx));
    assert!(legacy.exists() && !dir.join("hosts.enc").exists());
    // Too short, or the two fields differ: nothing is created and the dialog stays.
    for (first, second) in [("short", "short"), ("longenough1", "longenough2")] {
        type_text(cx, first);
        cx.simulate_keystrokes("tab");
        type_text(cx, second);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert!(root.read_with(cx, |r, _| matches!(r.overlay, Some(Overlay::Unlock(_)))));
        assert!(!secrets::file_exists());
        // Escape leaves the hosts locked; clicking the note asks again.
        cx.simulate_keystrokes("escape");
        assert!(
            root.read_with(cx, |r, _| !matches!(r.overlay, Some(Overlay::Unlock(_)))
                && matches!(r.hosts_state, HostsState::Locked))
        );
        root.update_in(cx, Workspace::load_hosts);
        cx.run_until_parked();
    }
    type_text(cx, "masterpass1");
    cx.simulate_keystrokes("tab");
    type_text(cx, "masterpass1");
    cx.simulate_keystrokes("enter");
    wait(cx, &root, "the hosts", |r, _| {
        matches!(r.hosts_state, HostsState::Ready(_))
    });
    assert!(secrets::file_exists() && secrets::is_unlocked());
    root.read_with(cx, |r, _| assert_eq!(r.cfg.hosts, vec![host.clone()]));
    assert!(!legacy.exists() && dir.join("hosts.enc").exists());
    for (f, _) in others {
        assert!(!dir.join(f).exists(), "{f} is still there");
    }
    let tagged = std::fs::read_to_string(dir.join("host_keys")).unwrap();
    assert!(tagged.contains("ssh-ed25519") && !tagged.contains("127.0.0.1"));

    let acct = host.account();
    secrets::set(Kind::Password, &acct, "hunter2").unwrap();
    if docker() {
        root.update_in(cx, |r, w, cx| r.open_host(0, Open::Shell, w, cx));
        wait(cx, &root, "a shell from the secrets file", |r, _| {
            r.active_terminal().is_some()
        });
    }

    // Settings: lock, then unlock with a wrong and the right password.
    root.update_in(cx, Workspace::open_settings);
    let settings = root.read_with(cx, |r, _| r.settings.clone().unwrap());
    settings.update(cx, |_, cx| cx.emit(SettingsEvent::Lock));
    cx.run_until_parked();
    assert!(!secrets::is_unlocked());
    settings.update(cx, |_, cx| cx.emit(SettingsEvent::Unlock));
    cx.run_until_parked();
    type_text(cx, "wrongpass");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(root.read_with(cx, |r, _| matches!(r.overlay, Some(Overlay::Unlock(_)))));
    assert!(!secrets::is_unlocked());
    type_text(cx, "masterpass1");
    cx.simulate_keystrokes("enter");
    wait(cx, &root, "the unlock", |r, _| {
        !matches!(r.overlay, Some(Overlay::Unlock(_)))
    });
    assert!(secrets::is_unlocked());

    // Locked, adding a host asks for the password before the form opens.
    secrets::lock();
    root.update_in(cx, |r, w, cx| r.open_form(None, w, cx));
    assert!(
        root.read_with(cx, |r, _| matches!(r.overlay, Some(Overlay::Unlock(_)))
            && !matches!(r.overlay, Some(Overlay::Form(_))))
    );
    type_text(cx, "masterpass1");
    cx.simulate_keystrokes("enter");
    wait(cx, &root, "the form", |r, _| {
        matches!(r.overlay, Some(Overlay::Form(_)))
    });
    root.update_in(cx, |r, w, cx| {
        r.overlay = None;
        w.focus(&r.focus, cx);
    });

    // Change the master password.
    settings.update(cx, |_, cx| cx.emit(SettingsEvent::ChangeMaster));
    cx.run_until_parked();
    type_text(cx, "masterpass2");
    cx.simulate_keystrokes("tab");
    type_text(cx, "masterpass2");
    cx.simulate_keystrokes("enter");
    wait(cx, &root, "the change", |r, _| {
        !matches!(r.overlay, Some(Overlay::Unlock(_)))
    });
    assert!(status(&root, cx).contains("changed"));
    secrets::lock();
    assert!(matches!(
        secrets::unlock("masterpass1"),
        Err(wiz_core::Error::WrongMasterPassword)
    ));
    secrets::unlock("masterpass2").unwrap();
    assert_eq!(
        secrets::get(Kind::Password, &acct)
            .unwrap()
            .map(|s| s.reveal().to_string())
            .as_deref(),
        Some("hunter2")
    );

    // Deleting the host removes its secret from the file.
    root.update_in(cx, |r, w, cx| {
        r.overlay = Some(Overlay::ConfirmDelete(0));
        r.answer_delete_host(true, w, cx);
    });
    assert!(secrets::get(Kind::Password, &acct).unwrap().is_none());
    root.read_with(cx, |r, _| assert!(r.cfg.hosts.is_empty()));

    // Store switching touches the real Keychain (macOS only), like the core Keychain test.
    #[cfg(target_os = "macos")]
    if docker() {
        // Switch to the Keychain and back with a throwaway host: the secret moves both ways.
        let temp = test_host(&format!("switch{}", std::process::id()));
        let tacct = temp.account();
        root.update(cx, |r, _| r.cfg.hosts.push(temp));
        secrets::set(Kind::Password, &tacct, "moveme").unwrap();
        settings.update(cx, |_, cx| {
            cx.emit(SettingsEvent::SwitchStore(Store::Keychain))
        });
        cx.run_until_parked();
        assert_eq!(secrets::store(), Store::Keychain);
        assert_eq!(crate::prefs::get().secret_store(), "keychain");
        assert!(
            status(&root, cx).contains("Moved 2 secrets."),
            "{}",
            status(&root, cx)
        );
        assert_eq!(
            secrets::keychain::get(Kind::Password, &tacct)
                .unwrap()
                .map(|s| s.reveal().to_string())
                .as_deref(),
            Some("moveme")
        );
        let account = DataKey::current().unwrap().account();
        assert!(
            secrets::keychain::get(Kind::DataKey, &account)
                .unwrap()
                .is_some()
        );
        // Back to the file, locked first: it asks for the master password, then moves.
        secrets::lock();
        settings.update(cx, |_, cx| cx.emit(SettingsEvent::SwitchStore(Store::File)));
        cx.run_until_parked();
        assert!(root.read_with(cx, |r, _| matches!(r.overlay, Some(Overlay::Unlock(_)))));
        assert_eq!(secrets::store(), Store::Keychain);
        type_text(cx, "masterpass2");
        cx.simulate_keystrokes("enter");
        wait(cx, &root, "the switch", |r, _| {
            !matches!(r.overlay, Some(Overlay::Unlock(_)))
        });
        assert_eq!(secrets::store(), Store::File);
        assert!(
            secrets::keychain::get(Kind::Password, &tacct)
                .unwrap()
                .is_none()
        );
        assert!(
            secrets::keychain::get(Kind::DataKey, &account)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            secrets::get(Kind::Password, &tacct)
                .unwrap()
                .map(|s| s.reveal().to_string())
                .as_deref(),
            Some("moveme")
        );
    }
}

#[gpui::test]
fn quick_connect_save_as_host_stores_secret(cx: &mut TestAppContext) {
    let _g = setup();
    let (root, cx) = open_root(cx);
    let host = test_host("tester");
    let creds = Credentials::Password(Secret::new("hunter2").unwrap());
    root.update_in(cx, |r, w, cx| {
        r.quick_connect(host.clone(), creds, true, w, cx)
    });
    cx.run_until_parked();
    root.read_with(cx, |r, _| {
        assert_eq!(r.cfg.hosts, vec![host.clone()]);
        assert!(r.quick.is_empty());
    });
    assert_eq!(
        secrets::get(Kind::Password, &host.account())
            .unwrap()
            .map(|s| s.reveal().to_string())
            .as_deref(),
        Some("hunter2")
    );
    let saved = Config::load(
        &Config::default_path().unwrap(),
        &DataKey::current().unwrap(),
    )
    .unwrap();
    assert_eq!(saved.hosts, vec![host.clone()]);
    if docker() {
        wait(cx, &root, "the saved host's shell", |r, _| {
            r.active_terminal().is_some()
        });
    }
    // Same target again with "save": not duplicated.
    let creds = Credentials::Password(Secret::new("hunter2").unwrap());
    root.update_in(cx, |r, w, cx| {
        r.quick_connect(host.clone(), creds, true, w, cx)
    });
    cx.run_until_parked();
    root.read_with(cx, |r, _| assert_eq!(r.cfg.hosts.len(), 1));
}

#[gpui::test]
fn import_adds_new_hosts_and_keeps_passwords_out_of_the_hosts_file(cx: &mut TestAppContext) {
    use crate::dialogs::import::ImportEvent;
    use wiz_core::import::{Source, State, parse};
    let _g = setup();
    let (root, cx) = open_root(cx);
    let existing = test_host("tester");
    root.update(cx, |r, cx| {
        r.cfg.hosts.push(existing.clone());
        r.save_config(cx);
    });
    let csv = format!(
        "name,host,port,user,password\nnew,new.lan,22,deploy,importpw1\nold,{},{},{},x\n",
        existing.host, existing.port, existing.user
    );
    let found = parse(Source::Csv, &csv, "me", std::slice::from_ref(&existing)).unwrap();
    assert_eq!(found[1].state, State::Duplicate);
    let picked: Vec<_> = found
        .into_iter()
        .filter(|c| c.state == State::New)
        .collect();
    root.update_in(cx, Workspace::open_import);
    let dialog = root.read_with(cx, |r, _| match &r.overlay {
        Some(Overlay::Import(d)) => d.clone(),
        _ => panic!("import dialog not open"),
    });
    dialog.update(cx, |_, cx| cx.emit(ImportEvent::Import(picked)));
    cx.run_until_parked();
    root.read_with(cx, |r, _| {
        assert!(r.overlay.is_none());
        assert_eq!(r.cfg.hosts.len(), 2);
        assert_eq!(r.cfg.hosts[1].account(), "deploy@new.lan:22");
    });
    assert_eq!(
        secrets::get(Kind::Password, "deploy@new.lan:22")
            .unwrap()
            .map(|s| s.reveal().to_string())
            .as_deref(),
        Some("importpw1")
    );
    let sealed = std::fs::read(Config::default_path().unwrap()).unwrap();
    let plain = DataKey::current().unwrap().open("hosts", &sealed).unwrap();
    let text = String::from_utf8_lossy(&plain);
    assert!(text.contains("new.lan") && !text.contains("importpw1"));
}

#[gpui::test]
fn status_messages_hide_after_a_while(cx: &mut TestAppContext) {
    let _g = setup();
    let (root, cx) = open_root(cx);
    let shown = |root: &Entity<Workspace>, cx: &mut VisualTestContext| {
        cx.run_until_parked();
        root.read_with(cx, |r, _| r.status.as_ref().map(|s| s.message.to_string()))
    };

    root.update(cx, |r, cx| {
        r.set_status("info", false);
        cx.notify();
    });
    assert_eq!(shown(&root, cx).as_deref(), Some("info"));
    cx.executor()
        .advance_clock(Duration::from_secs(STATUS_SECS - 1));
    assert_eq!(shown(&root, cx).as_deref(), Some("info"));
    cx.executor().advance_clock(Duration::from_secs(1));
    assert_eq!(shown(&root, cx), None);

    // Errors stay longer, and a newer message is not cut short by an older timer.
    root.update(cx, |r, cx| {
        r.set_status("first", true);
        cx.notify();
    });
    cx.run_until_parked();
    cx.executor()
        .advance_clock(Duration::from_secs(STATUS_ERROR_SECS - 2));
    root.update(cx, |r, cx| {
        r.set_status("second", true);
        cx.notify();
    });
    cx.executor().advance_clock(Duration::from_secs(5));
    assert_eq!(shown(&root, cx).as_deref(), Some("second"));
    cx.executor()
        .advance_clock(Duration::from_secs(STATUS_ERROR_SECS - 5));
    assert_eq!(shown(&root, cx), None);
}

/// Open a tab that needs no server: container logs (fetching them fails quietly here).
fn logs_tab(root: &Entity<Workspace>, cx: &mut VisualTestContext, name: &str) {
    root.update_in(cx, |r, w, cx| {
        let view = cx.new(|cx| LogView::new(Backend::Local, name.into(), cx));
        r.open_view(name.into(), ViewKind::Logs(view), None, None, w, cx);
    });
}

#[gpui::test]
fn dont_ask_again_turns_the_close_question_off(cx: &mut TestAppContext) {
    let _g = setup();
    let (root, cx) = open_root(cx);
    logs_tab(&root, cx, "web");
    assert!(crate::prefs::get().confirm_close());
    let id = root.read_with(cx, |r, _| r.tabs[0].id);
    root.update_in(cx, |r, w, cx| {
        r.overlay = Some(Overlay::ConfirmClose(id, None, true));
        w.focus(&r.focus, cx);
    });
    cx.simulate_keystrokes("enter");
    assert!(root.read_with(cx, |r, _| r.tabs.is_empty() && r.overlay.is_none()));
    assert!(!crate::prefs::get().confirm_close());
}

#[gpui::test]
fn any_tabs_merge_into_a_split_and_come_apart_again(cx: &mut TestAppContext) {
    let _g = setup();
    let (root, cx) = open_root(cx);
    logs_tab(&root, cx, "web");
    logs_tab(&root, cx, "db");
    let (web, db) = root.read_with(cx, |r, _| (r.tabs[0].id, r.tabs[1].id));
    root.update(cx, |r, cx| r.toggle_pin_tab(web, cx));
    root.update_in(cx, |r, w, cx| r.merge_tab(db, web, w, cx));
    root.read_with(cx, |r, cx| {
        assert_eq!(r.tabs.len(), 1);
        assert_eq!(r.tabs[0].id, web);
        let t = &r.tabs[0];
        let titles: Vec<_> = t.panes.iter().map(|p| p.title(cx)).collect();
        assert_eq!(titles, ["web", "db"]);
    });
    root.update_in(cx, |r, w, cx| r.close_pane(0, 0, w, cx));
    root.read_with(cx, |r, _| {
        assert_eq!(r.tabs.len(), 1);
        assert_eq!(r.tabs[0].label.as_ref(), "db");
        assert!(r.tabs[0].pinned);
        assert_eq!(r.tabs[0].id, web);
        assert!(matches!(r.tabs[0].single_view(), Some(ViewKind::Logs(_))));
    });
}

#[gpui::test]
fn a_tab_dropped_on_the_open_tab_joins_its_split(cx: &mut TestAppContext) {
    let _g = setup();
    crate::prefs::update(|s| s.animations = Some(false)).unwrap();
    let (root, cx) = open_root(cx);
    logs_tab(&root, cx, "web");
    logs_tab(&root, cx, "db");
    let none = gpui::Modifiers::none();
    let left = gpui::MouseButton::Left;
    cx.simulate_mouse_down(gpui::point(px(100.), px(15.)), left, none);
    for x in [120., 300., 700.] {
        cx.simulate_mouse_move(gpui::point(px(x), px(x - 100.)), left, none);
        cx.run_until_parked();
    }
    cx.simulate_mouse_up(gpui::point(px(700.), px(600.)), left, none);
    cx.run_until_parked();
    root.read_with(cx, |r, cx| {
        assert_eq!(r.tabs.len(), 1);
        let t = &r.tabs[0];
        let titles: Vec<_> = t.panes.iter().map(|p| p.title(cx)).collect();
        assert_eq!(titles, ["db", "web"]);
    });
}

#[gpui::test]
fn a_click_inside_a_docker_pane_focuses_it(cx: &mut TestAppContext) {
    let _g = setup();
    crate::prefs::update(|s| s.animations = Some(false)).unwrap();
    let (root, cx) = open_root(cx);
    logs_tab(&root, cx, "web");
    root.update_in(cx, |r, w, cx| {
        let view = cx.new(|cx| DockerView::new(Backend::Local, false, cx));
        r.open_view("docker".into(), ViewKind::Docker(view), None, None, w, cx);
    });
    let (web, dock) = root.read_with(cx, |r, _| (r.tabs[0].id, r.tabs[1].id));
    root.update_in(cx, |r, w, cx| r.merge_tab(dock, web, w, cx));
    let logs = root.update(cx, |r, cx| {
        r.active_terminal().unwrap().panes[0].focus_handle(cx)
    });
    cx.update(|w, cx| w.focus(&logs, cx));
    cx.run_until_parked();
    let pane = |cx: &mut VisualTestContext| {
        root.update_in(cx, |r, w, cx| {
            Workspace::focused_pane(r.active_terminal().unwrap(), w, cx)
        })
    };
    assert_eq!(pane(cx), 0);
    cx.simulate_click(gpui::point(px(1050.), px(700.)), gpui::Modifiers::none());
    assert_eq!(pane(cx), 1);
}

#[gpui::test]
fn a_tab_moves_into_its_own_window_and_back(cx: &mut TestAppContext) {
    let _g = setup();
    let (root, cx) = open_root(cx);
    logs_tab(&root, cx, "web");
    logs_tab(&root, cx, "db");
    let db = root.read_with(cx, |r, _| r.tabs[1].id);
    root.update_in(cx, |r, w, cx| r.pop_out(db, w, cx));
    cx.run_until_parked();
    let main = cx.window_handle().downcast::<Workspace>().unwrap();
    let popped = cx.read(|cx| {
        cx.windows()
            .into_iter()
            .filter(|w| w.window_id() != main.window_id())
            .find_map(|w| w.downcast::<Workspace>())
    });
    let popped = popped.expect("a second window");
    assert_eq!(labels(&root, cx), ["web"]);
    let tabs = |cx: &mut VisualTestContext| {
        cx.read(|cx| {
            popped
                .read(cx)
                .map(|w| w.tabs.iter().map(|t| t.id).collect::<Vec<_>>())
        })
    };
    let ids = tabs(cx).unwrap();
    assert_eq!(ids.len(), 1);
    popped
        .update(cx, |w, window, cx| w.move_to(ids[0], main, window, cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(labels(&root, cx), ["web", "db"]);
    assert_eq!(cx.read(|cx| cx.windows().len()), 1);
}

#[test]
fn help_lists_every_bound_command() {
    let _g = setup();
    let sections = help::sections();
    for (id, name) in crate::shortcuts::COMMANDS {
        let rows: Vec<_> = sections
            .iter()
            .flat_map(|(_, rows)| rows)
            .filter(|r| r.name == *name)
            .collect();
        assert!(rows.len() <= 1, "{id}");
        if crate::shortcuts::keys(id).is_some() {
            assert!(
                rows.first()
                    .is_some_and(|r| r.keys.contains(&crate::shortcuts::label(id))),
                "{id}"
            );
        }
    }
    for (group, rows) in &sections {
        assert!(!rows.is_empty(), "{group}");
        assert!(rows.iter().all(|r| !r.keys.is_empty()), "{group}");
    }
}

#[gpui::test]
fn help_opens_from_its_shortcut_and_closes_with_escape(cx: &mut TestAppContext) {
    let _g = setup();
    let (root, cx) = open_root(cx);
    cx.dispatch_action(ShowHelp);
    assert!(root.read_with(cx, |r, _| matches!(r.overlay, Some(Overlay::Help))));
    cx.simulate_keystrokes("escape");
    assert!(root.read_with(cx, |r, _| !matches!(r.overlay, Some(Overlay::Help))));
}

#[gpui::test]
fn the_shortcuts_list_opens_over_the_tour_and_returns_to_it(cx: &mut TestAppContext) {
    let _g = setup();
    let (root, cx) = open_root(cx);
    root.update_in(cx, Workspace::show_welcome);
    root.update(cx, |r, cx| r.welcome_go(3, cx));
    cx.dispatch_action(ShowHelp);
    assert!(root.read_with(cx, |r, _| matches!(r.overlay, Some(Overlay::Help))));
    assert_eq!(crate::prefs::get().last_seen_version, None);
    cx.simulate_keystrokes("escape");
    assert!(root.read_with(cx, |r, _| matches!(
        r.overlay,
        Some(Overlay::Welcome { step: 3, .. })
    )));
}

#[gpui::test]
fn the_master_password_dialog_opens_over_the_tour_and_returns_to_it(cx: &mut TestAppContext) {
    let _g = setup();
    let (root, cx) = open_root(cx);
    root.update_in(cx, Workspace::show_welcome);
    root.update(cx, |r, cx| r.welcome_go(3, cx));
    root.update_in(cx, |r, w, cx| r.show_unlock(UnlockMode::Create, w, cx));
    cx.run_until_parked();
    assert!(root.read_with(cx, |r, _| matches!(r.overlay, Some(Overlay::Unlock(_)))));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(root.read_with(cx, |r, _| matches!(
        r.overlay,
        Some(Overlay::Welcome { step: 3, .. })
    )));
}

fn labels(root: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    root.read_with(cx, |r, _| {
        r.tabs.iter().map(|t| t.label.to_string()).collect()
    })
}

#[gpui::test]
fn settings_close_back_to_where_they_opened(cx: &mut TestAppContext) {
    let _g = setup();
    let (root, cx) = open_root(cx);
    let page = |cx: &mut VisualTestContext| root.read_with(cx, |r, _| r.page);
    // The settings shortcut and button toggle.
    cx.dispatch_action(OpenSettings);
    assert!(page(cx) == Page::Settings);
    cx.dispatch_action(OpenSettings);
    assert!(page(cx) == Page::Home);
    // Escape closes, back to the tab it was opened from.
    logs_tab(&root, cx, "a");
    logs_tab(&root, cx, "b");
    cx.dispatch_action(SelectTab(0));
    cx.dispatch_action(OpenSettings);
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    assert!(page(cx) == Page::Tab);
    assert_eq!(root.read_with(cx, |r, _| r.active), 0);
}

#[gpui::test]
fn tab_groups_keep_their_tabs_together(cx: &mut TestAppContext) {
    let _g = setup();
    let (root, cx) = open_root(cx);
    for name in ["a", "b", "c", "d"] {
        logs_tab(&root, cx, name);
    }
    let id = |cx: &mut VisualTestContext, name: &str| {
        root.read_with(cx, |r, _| {
            r.tabs.iter().find(|t| t.label == name).unwrap().id
        })
    };
    let grouped = |cx: &mut VisualTestContext| {
        root.read_with(cx, |r, _| {
            r.tabs
                .iter()
                .filter(|t| t.group.is_some())
                .map(|t| t.label.to_string())
                .collect::<Vec<_>>()
        })
    };
    let (b, c, d) = (id(cx, "b"), id(cx, "c"), id(cx, "d"));
    root.update_in(cx, |r, w, cx| {
        r.new_group(b, w, cx);
        r.finish_rename(true, w, cx);
    });
    let g = root.read_with(cx, |r, _| r.groups[0].id);

    root.update(cx, |r, cx| r.set_tab_group(d, Some(g), cx));
    assert_eq!(labels(&root, cx), ["a", "b", "d", "c"]);
    root.update(cx, |r, cx| r.move_tab(c, 1, cx));
    assert_eq!(labels(&root, cx), ["a", "c", "b", "d"]);
    assert_eq!(grouped(cx), ["c", "b", "d"]);
    root.update(cx, |r, cx| r.set_tab_group(c, None, cx));
    assert_eq!(labels(&root, cx), ["a", "b", "d", "c"]);
    assert_eq!(grouped(cx), ["b", "d"]);

    cx.dispatch_action(SelectTab(0));
    root.update(cx, |r, cx| r.toggle_group(g, cx));
    root.read_with(cx, |r, _| {
        assert!(r.tab_hidden(1) && r.tab_hidden(2) && !r.tab_hidden(3));
        assert_eq!(r.strip_item(1), 1);
        assert_eq!(r.strip_item(3), 2);
    });
    cx.dispatch_action(SelectTab(2));
    assert!(root.read_with(cx, |r, _| !r.groups[0].collapsed && !r.tab_hidden(1)));
    assert_eq!(root.read_with(cx, |r, _| r.strip_item(2)), 3);

    root.update(cx, |r, cx| r.toggle_pin_tab(b, cx));
    assert_eq!(labels(&root, cx), ["b", "a", "d", "c"]);
    assert_eq!(grouped(cx), ["d"]);
    root.update_in(cx, |r, w, cx| r.close_tab(2, w, cx));
    assert!(root.read_with(cx, |r, _| r.groups.is_empty()));
}

#[gpui::test]
fn tabs_that_do_not_fit_are_flagged_and_listed(cx: &mut TestAppContext) {
    let _g = setup();
    let (root, cx) = open_root(cx);
    logs_tab(&root, cx, "a");
    cx.run_until_parked();
    assert_eq!(
        root.read_with(cx, |r, _| r.tabs_out_of_view(px(1400.))),
        (false, false)
    );
    for i in 0..7 {
        logs_tab(&root, cx, &format!("t{i}"));
    }
    cx.run_until_parked();
    assert_eq!(
        root.read_with(cx, |r, _| r.tabs_out_of_view(px(1400.))),
        (false, false)
    );
    for i in 7..15 {
        logs_tab(&root, cx, &format!("t{i}"));
    }
    cx.run_until_parked();
    assert_eq!(
        root.read_with(cx, |r, _| r.tabs_out_of_view(px(1400.))),
        (true, false)
    );
    cx.dispatch_action(SelectTab(0));
    cx.run_until_parked();
    assert_eq!(
        root.read_with(cx, |r, _| r.tabs_out_of_view(px(1400.))),
        (false, true)
    );

    root.update_in(cx, |r, w, cx| {
        let at = gpui::point(px(900.), px(10.));
        r.open_menu(Menu::Hosts(None), at, w, cx);
        r.open_tab_list(at, w, cx)
    });
    assert!(root.read_with(cx, |r, _| matches!(r.menu, Some((Menu::TabList, _)))));
    cx.simulate_keystrokes("escape");
    assert!(root.read_with(cx, |r, _| r.menu.is_none()));

    root.update_in(cx, |r, w, cx| {
        while r.tabs.len() > 8 {
            r.close_tab(r.tabs.len() - 1, w, cx);
        }
        let id = r.tabs[1].id;
        r.new_group(id, w, cx);
        r.finish_rename(true, w, cx);
    });
    cx.run_until_parked();
    assert_eq!(
        root.read_with(cx, |r, _| r.tabs_out_of_view(px(1400.))),
        (false, false)
    );
}

#[gpui::test]
fn select_tab_by_number_and_pin(cx: &mut TestAppContext) {
    let _g = setup();
    let (root, cx) = open_root(cx);
    for name in ["a", "b", "c"] {
        logs_tab(&root, cx, name);
    }
    let active =
        |cx: &mut VisualTestContext| root.read_with(cx, |r, _| r.tabs[r.active].label.to_string());
    cx.dispatch_action(SelectTab(1));
    assert_eq!(active(cx), "b");
    // Past the last tab: nothing changes.
    cx.dispatch_action(SelectTab(8));
    assert_eq!(active(cx), "b");

    // Pinned tabs move to the front in pin order; the selected tab stays selected.
    let id = |cx: &mut VisualTestContext, name: &str| {
        root.read_with(cx, |r, _| {
            r.tabs.iter().find(|t| t.label == name).unwrap().id
        })
    };
    let (a, c) = (id(cx, "a"), id(cx, "c"));
    root.update(cx, |r, cx| r.toggle_pin_tab(c, cx));
    assert_eq!(labels(&root, cx), ["c", "a", "b"]);
    root.update(cx, |r, cx| r.toggle_pin_tab(a, cx));
    assert_eq!(labels(&root, cx), ["c", "a", "b"]);
    assert_eq!(active(cx), "b");
    // Unpinning puts it right after the pinned ones.
    root.update(cx, |r, cx| r.toggle_pin_tab(c, cx));
    assert_eq!(labels(&root, cx), ["a", "c", "b"]);
    assert_eq!(active(cx), "b");

    // Dragging moves a tab, but never between pinned and unpinned ones.
    let b = id(cx, "b");
    root.update(cx, |r, cx| r.move_tab(b, 0, cx));
    assert_eq!(labels(&root, cx), ["a", "b", "c"]);
    root.update(cx, |r, cx| r.move_tab(b, 2, cx));
    assert_eq!(labels(&root, cx), ["a", "c", "b"]);
    root.update(cx, |r, cx| r.move_tab(a, 2, cx));
    assert_eq!(labels(&root, cx), ["a", "c", "b"]);
    assert_eq!(active(cx), "b");

    // Middle click closes a tab, but not a pinned one.
    let middle = |cx: &mut VisualTestContext, x: f32| {
        cx.simulate_event(gpui::MouseDownEvent {
            position: gpui::point(px(x), px(15.)),
            modifiers: gpui::Modifiers::default(),
            button: gpui::MouseButton::Middle,
            click_count: 1,
            first_mouse: false,
        });
    };
    // Tabs start after the hat: pinned "a" is 40 px wide, then "c" at 222 px.
    middle(cx, 60.);
    assert_eq!(labels(&root, cx), ["a", "c", "b"]);
    middle(cx, 150.);
    assert_eq!(labels(&root, cx), ["a", "b"]);

    // The right-click menu closes with Escape.
    root.update_in(cx, |r, w, cx| {
        r.open_menu(Menu::Tab(a), gpui::point(px(10.), px(10.)), w, cx)
    });
    cx.simulate_keystrokes("escape");
    assert!(root.read_with(cx, |r, _| r.menu.is_none()));
}

#[gpui::test]
fn a_wide_tab_ends_where_the_host_list_does(cx: &mut TestAppContext) {
    let _g = setup();
    let (root, cx) = open_root(cx);
    let (w, _) = root.read_with(cx, |r, _| r.tab_width(px(1400.)));
    assert_eq!(38. + w, 260.);
}

#[gpui::test]
fn dialogs_block_clicks_behind_them(cx: &mut TestAppContext) {
    let _g = setup();
    let (root, cx) = open_root(cx);
    logs_tab(&root, cx, "a");
    cx.dispatch_action(QuickConnect);
    cx.run_until_parked();
    // A right click on the tab under the backdrop does not open its menu.
    cx.simulate_event(gpui::MouseDownEvent {
        position: gpui::point(px(100.), px(15.)),
        modifiers: gpui::Modifiers::default(),
        button: gpui::MouseButton::Right,
        click_count: 1,
        first_mouse: false,
    });
    assert!(root.read_with(cx, |r, _| r.menu.is_none()));
    // A click inside quick connect keeps it, a click outside closes it.
    cx.simulate_click(gpui::point(px(700.), px(450.)), gpui::Modifiers::default());
    assert!(root.read_with(cx, |r, _| matches!(r.overlay, Some(Overlay::Quick(_)))));
    cx.simulate_click(gpui::point(px(20.), px(800.)), gpui::Modifiers::default());
    assert!(root.read_with(cx, |r, _| !matches!(r.overlay, Some(Overlay::Quick(_)))));
    // So does the delete question, but not for a press on the window buttons above it
    // (only pressed here: the test window can't really zoom).
    root.update(cx, |r, cx| {
        r.cfg.hosts.push(test_host("deluser"));
        r.overlay = Some(Overlay::ConfirmDelete(0));
        cx.notify();
    });
    cx.run_until_parked();
    cx.simulate_event(gpui::MouseDownEvent {
        position: gpui::point(px(1339.), px(15.)),
        modifiers: gpui::Modifiers::default(),
        button: gpui::MouseButton::Left,
        click_count: 1,
        first_mouse: false,
    });
    assert!(root.read_with(cx, |r, _| matches!(
        r.overlay,
        Some(Overlay::ConfirmDelete(_))
    )));
    cx.simulate_click(gpui::point(px(20.), px(800.)), gpui::Modifiers::default());
    assert!(root.read_with(cx, |r, _| !matches!(
        r.overlay,
        Some(Overlay::ConfirmDelete(_))
    ) && r.cfg.hosts.len() == 1));
    // The master password dialog cancels the same way.
    root.update_in(cx, |r, w, cx| r.show_unlock(UnlockMode::for_file(), w, cx));
    cx.run_until_parked();
    cx.simulate_click(gpui::point(px(20.), px(800.)), gpui::Modifiers::default());
    assert!(root.read_with(cx, |r, _| !matches!(r.overlay, Some(Overlay::Unlock(_)))));
}

#[gpui::test]
fn rename_tab_for_the_session(cx: &mut TestAppContext) {
    let _g = setup();
    let (root, cx) = open_root(cx);
    // Focus changes are only reported for the active window.
    cx.update(|w, _| w.activate_window());
    logs_tab(&root, cx, "a");
    let id = root.read_with(cx, |r, _| r.tabs[0].id);
    let name = |cx: &mut VisualTestContext| {
        root.read_with(cx, |r, _| r.tabs[0].name.as_ref().map(ToString::to_string))
    };
    let rename = |cx: &mut VisualTestContext| {
        root.update_in(cx, |r, w, cx| r.start_rename(id, w, cx));
        cx.run_until_parked();
    };
    // The old name is selected, so typing replaces it; Enter keeps it.
    rename(cx);
    type_text(cx, "web");
    cx.simulate_keystrokes("enter");
    assert_eq!(name(cx).as_deref(), Some("web"));
    assert!(root.read_with(cx, |r, _| r.renaming.is_none()));
    // Escape throws the edit away.
    rename(cx);
    type_text(cx, "db");
    cx.simulate_keystrokes("escape");
    assert_eq!(name(cx).as_deref(), Some("web"));
    // Clicking away (here the hat, for the hosts page) keeps it.
    rename(cx);
    type_text(cx, "db");
    cx.simulate_click(gpui::point(px(19.), px(15.)), gpui::Modifiers::default());
    assert_eq!(name(cx).as_deref(), Some("db"));
    // An empty name goes back to the default title.
    rename(cx);
    cx.simulate_keystrokes("backspace enter");
    assert_eq!(name(cx), None);
}

#[gpui::test]
fn one_click_presses_one_button(cx: &mut TestAppContext) {
    let _g = setup();
    let (root, cx) = open_root(cx);
    // The settings button ends 4 px before the window buttons (1400 - 121); this is the
    // edge it would share with the eye button without the gap.
    cx.simulate_click(gpui::point(px(1251.), px(15.)), gpui::Modifiers::default());
    assert!(root.read_with(cx, |r, _| r.page == Page::Settings));
    assert!(!crate::prefs::get().hide_sensitive());
}

/// Press and release a key: gpui clicks a focused control on the release.
fn press(cx: &mut VisualTestContext, key: &str) {
    cx.simulate_keystrokes(key);
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse_with_os(key, crate::platform::OS).unwrap(),
    });
}

fn focused(cx: &mut VisualTestContext, handle: &FocusHandle) -> bool {
    cx.update(|w, _| handle.is_focused(w))
}

#[gpui::test]
fn tab_strip_by_keyboard(cx: &mut TestAppContext) {
    let _g = setup();
    let (root, cx) = open_root(cx);
    cx.update(|w, _| w.activate_window());
    for name in ["a", "b", "c"] {
        logs_tab(&root, cx, name);
    }
    cx.dispatch_action(SelectTab(0));
    let tab =
        |cx: &mut VisualTestContext, ix: usize| root.read_with(cx, |r, _| r.tabs[ix].focus.clone());
    let home = root.read_with(cx, |r, _| r.home_focus.clone());

    // The shortcut lands on the selected tab; the arrows move focus without selecting.
    cx.dispatch_action(FocusTabs);
    let a = tab(cx, 0);
    assert!(focused(cx, &a));
    cx.simulate_keystrokes("right");
    let b = tab(cx, 1);
    assert!(focused(cx, &b));
    assert_eq!(root.read_with(cx, |r, _| r.active), 0);
    // Enter selects, and focus goes to the tab's content.
    press(cx, "enter");
    assert_eq!(root.read_with(cx, |r, _| r.active), 1);
    assert!(!focused(cx, &b));

    cx.dispatch_action(FocusTabs);
    cx.simulate_keystrokes("home");
    assert!(focused(cx, &home));
    cx.simulate_keystrokes("end");
    let c = tab(cx, 2);
    assert!(focused(cx, &c));
    // Shift and an arrow move the tab, which keeps focus.
    cx.simulate_keystrokes("shift-left shift-left");
    assert_eq!(labels(&root, cx), ["c", "a", "b"]);
    assert!(focused(cx, &c));
    // Delete closes it.
    cx.simulate_keystrokes("delete");
    assert_eq!(labels(&root, cx), ["a", "b"]);

    // Shift+F10 opens the tab menu, Down enters it, Enter picks "Pin tab" (for "b", which
    // moves to the front).
    cx.dispatch_action(FocusTabs);
    cx.simulate_keystrokes("shift-f10");
    assert!(root.read_with(cx, |r, _| matches!(r.menu, Some((Menu::Tab(_), _)))));
    cx.simulate_keystrokes("down");
    press(cx, "enter");
    assert!(root.read_with(cx, |r, _| r.menu.is_none() && r.tabs[0].pinned));
    assert_eq!(labels(&root, cx), ["b", "a"]);

    // Keys the rename field inside a tab leaves alone are not for the tab either.
    let a = root.read_with(cx, |r, _| r.tabs[1].id);
    root.update_in(cx, |r, w, cx| r.start_rename(a, w, cx));
    cx.simulate_keystrokes("shift-f10");
    assert!(root.read_with(cx, |r, _| r.menu.is_none() && r.renaming.is_some()));
}

#[gpui::test]
fn tab_moves_between_controls_and_stays_in_dialogs(cx: &mut TestAppContext) {
    let _g = setup();
    let (root, cx) = open_root(cx);
    cx.update(|w, _| w.activate_window());
    logs_tab(&root, cx, "a");
    let view = root.read_with(cx, |r, cx| match r.tabs[0].single_view() {
        Some(ViewKind::Logs(v)) => v.read(cx).focus_handle(cx),
        _ => unreachable!(),
    });
    // From the tab strip, Tab reaches the page content.
    cx.dispatch_action(FocusTabs);
    let mut steps = 0;
    while !focused(cx, &view) {
        cx.simulate_keystrokes("tab");
        steps += 1;
        assert!(steps < 10, "Tab never reached the page");
    }
    // A mouse click on a title bar button leaves focus there.
    cx.simulate_click(gpui::point(px(1213.), px(15.)), gpui::Modifiers::default());
    assert!(crate::prefs::get().hide_sensitive());
    assert!(focused(cx, &view));
    root.update(cx, Workspace::toggle_hide);

    // In quick connect, Tab goes field to field, then over the buttons, and never leaves.
    cx.dispatch_action(QuickConnect);
    cx.run_until_parked();
    let dialog = root.read_with(cx, |r, cx| match &r.overlay {
        Some(Overlay::Quick(d)) => d.focus_handle(cx),
        _ => panic!("quick connect is not open"),
    });
    // It opens on the target field.
    let target = cx.update(|w, cx| w.focused(cx)).unwrap();
    type_text(cx, "tester@127.0.0.1:2222");
    cx.simulate_keystrokes("tab");
    type_text(cx, "hunter2");
    // Then close, the two auth buttons, save as host, cancel, connect, and the target again.
    for _ in 0..7 {
        cx.simulate_keystrokes("tab");
        assert!(cx.update(|w, cx| dialog.contains_focused(w, cx)));
    }
    assert!(focused(cx, &target));
    // The arrow keys on a button move like Tab: from the close button to the auth buttons.
    cx.simulate_keystrokes("tab tab");
    let close = cx.update(|w, cx| w.focused(cx)).unwrap();
    cx.simulate_keystrokes("right");
    assert!(!focused(cx, &close) && cx.update(|w, cx| dialog.contains_focused(w, cx)));
    cx.simulate_keystrokes("up");
    assert!(focused(cx, &close));
    cx.simulate_keystrokes("shift-tab shift-tab");
    assert!(focused(cx, &target));
    // The tab bar shortcut does not reach behind the dialog.
    cx.dispatch_action(FocusTabs);
    assert!(focused(cx, &target));
    // Enter on Cancel cancels: the form's Enter (connect) does not run as well.
    cx.simulate_keystrokes("shift-tab shift-tab");
    press(cx, "enter");
    assert!(
        root.read_with(cx, |r, _| !matches!(r.overlay, Some(Overlay::Quick(_)))
            && r.pending.is_empty())
    );
}

#[gpui::test]
fn host_key_question_takes_focus(cx: &mut TestAppContext) {
    let _g = setup();
    let (root, cx) = open_root(cx);
    cx.update(|w, _| w.activate_window());
    let modal = root.read_with(cx, |r, _| r.modal_focus.clone());
    let (reply, answer) = std::sync::mpsc::sync_channel(1);
    root.read_with(cx, |r, _| {
        r.trust_tx
            .send(TrustRequest {
                attempt: 0,
                proof: Proof::HostKey,
                host: "127.0.0.1".into(),
                port: 2222,
                fingerprint: "SHA256:x".into(),
                previous: None,
                reply,
            })
            .ok()
    });
    cx.run_until_parked();
    assert!(cx.update(|w, cx| modal.contains_focused(w, cx)));
    // Tab reaches its buttons and stays there; Escape says no.
    cx.simulate_keystrokes("tab");
    assert!(cx.update(|w, cx| modal.contains_focused(w, cx) && !modal.is_focused(w)));
    cx.simulate_keystrokes("escape");
    assert_eq!(answer.try_recv(), Ok(false));
    assert!(root.read_with(cx, |r, _| r.trust.is_empty()));
}

#[test]
fn the_trust_question_names_a_certificate_and_the_host() {
    use super::overlays::trust_title;
    let (reply, _answer) = std::sync::mpsc::sync_channel(1);
    let mut req = TrustRequest {
        attempt: 0,
        proof: Proof::Certificate,
        host: "10.0.0.5".into(),
        port: 3389,
        fingerprint: "SHA256:x".into(),
        previous: Some("SHA256:y".into()),
        reply,
    };
    let name = "windows".to_string();
    assert_eq!(
        trust_title(Some(&name), &req),
        format!("Certificate of {} changed", privacy::redact("windows"))
    );
    assert_eq!(trust_title(None, &req), "Certificate changed");
    req.proof = Proof::HostKey;
    assert_eq!(trust_title(None, &req), "Host key changed");
    req.previous = None;
    assert_eq!(trust_title(None, &req), "Trust this host?");
}

#[gpui::test]
fn rebound_shortcut_replaces_the_default(cx: &mut TestAppContext) {
    let _g = setup();
    let (root, cx) = open_root(cx);
    let default = crate::platform::default_shortcut("quick_connect").unwrap();
    crate::prefs::update(|s| {
        s.shortcuts = Some([("quick_connect".to_string(), "ctrl-alt-j".to_string())].into());
    })
    .unwrap();
    root.update(cx, Workspace::settings_changed);
    // The old keys do nothing any more, the new ones open the dialog.
    cx.simulate_keystrokes(default);
    assert!(root.read_with(cx, |r, _| !matches!(r.overlay, Some(Overlay::Quick(_)))));
    cx.simulate_keystrokes("ctrl-alt-j");
    assert!(root.read_with(cx, |r, _| matches!(r.overlay, Some(Overlay::Quick(_)))));
}

/// Open a terminal tab with quick connect on the first SSH test server.
fn quick_shell(root: &Entity<Workspace>, cx: &mut VisualTestContext, tabs: usize) {
    cx.dispatch_action(QuickConnect);
    type_text(cx, "tester@127.0.0.1:2222");
    cx.simulate_keystrokes("tab");
    type_text(cx, "hunter2");
    cx.simulate_keystrokes("enter");
    wait(cx, root, "a quick connect shell", |r, _| {
        r.tabs.len() == tabs
    });
}

#[gpui::test]
fn the_connection_closes_with_its_last_tab(cx: &mut TestAppContext) {
    let Some(_g) = docker_setup() else { return };
    let (root, cx) = open_root(cx);
    quick_shell(&root, cx, 1);
    let open = |cx: &mut VisualTestContext| {
        root.read_with(cx, |r, _| r.conns.values().any(|l| l.open().is_some()))
    };
    assert!(open(cx));
    root.update_in(cx, |r, w, cx| r.close_tab(0, w, cx));
    cx.run_until_parked();
    assert!(!open(cx));
}

#[gpui::test]
fn files_open_beside_the_shell(cx: &mut TestAppContext) {
    let Some(_g) = docker_setup() else { return };
    let (root, cx) = open_root(cx);
    quick_shell(&root, cx, 1);
    root.update_in(cx, Workspace::split_files);
    wait(cx, &root, "a files pane", |r, _| {
        r.active_terminal().is_some_and(|t| t.panes.len() == 2)
    });
    root.read_with(cx, |r, _| {
        let t = r.active_terminal().unwrap();
        assert!(t.panes[0].shell().is_some());
        assert!(matches!(
            t.panes[1].view().map(|v| &v.kind),
            Some(ViewKind::Sftp(_))
        ));
        assert_eq!(t.focused, 1);
    });
}

#[cfg(unix)]
#[gpui::test]
fn a_local_terminal_opens_as_a_tab_and_beside_itself(cx: &mut TestAppContext) {
    let _g = setup();
    let (root, cx) = open_root(cx);
    root.update_in(cx, |r, w, cx| r.open_local_shell(None, None, w, cx));
    wait(cx, &root, "a local terminal tab", |r, _| r.tabs.len() == 1);
    root.update_in(cx, Workspace::split_local_shell);
    wait(cx, &root, "a second local pane", |r, _| {
        r.active_terminal().is_some_and(|t| t.panes.len() == 2)
    });
    root.read_with(cx, |r, _| {
        let t = r.active_terminal().unwrap();
        assert!(
            t.panes
                .iter()
                .all(|p| p.shell().is_some_and(|s| s.conn.is_none()))
        );
        assert_eq!(t.focused, 1);
    });
}

#[cfg(unix)]
#[gpui::test]
fn the_new_local_terminal_shortcut_opens_a_tab(cx: &mut TestAppContext) {
    let _g = setup();
    let (root, cx) = open_root(cx);
    cx.dispatch_action(NewLocalTerminal);
    wait(cx, &root, "a local terminal tab", |r, _| r.tabs.len() == 1);
}

#[cfg(unix)]
#[gpui::test]
fn directional_splits_keep_their_arrangement(cx: &mut TestAppContext) {
    let _g = setup();
    let (root, cx) = open_root(cx);
    root.update_in(cx, |r, w, cx| r.open_local_shell(None, None, w, cx));
    wait(cx, &root, "a local terminal tab", |r, _| r.tabs.len() == 1);
    cx.dispatch_action(SplitDown);
    wait(cx, &root, "a pane below", |r, _| {
        r.active_terminal().is_some_and(|t| t.panes.len() == 2)
    });
    assert_eq!(
        root.read_with(cx, |r, _| r.active_terminal().unwrap().layout.clone()),
        vec![vec![0, 1]]
    );
    cx.dispatch_action(SplitLeft);
    wait(cx, &root, "a pane on the left", |r, _| {
        r.active_terminal().is_some_and(|t| t.panes.len() == 3)
    });
    assert_eq!(
        root.read_with(cx, |r, _| r.active_terminal().unwrap().layout.clone()),
        vec![vec![2], vec![0, 1]]
    );
    root.update_in(cx, |r, w, cx| r.close_pane(r.active, 0, w, cx));
    cx.run_until_parked();
    assert_eq!(
        root.read_with(cx, |r, _| r.active_terminal().unwrap().layout.clone()),
        vec![vec![1], vec![0]]
    );
}

#[gpui::test]
fn local_docker_opens_beside_the_shell(cx: &mut TestAppContext) {
    let Some(_g) = docker_setup() else { return };
    let (root, cx) = open_root(cx);
    quick_shell(&root, cx, 1);
    root.update_in(cx, Workspace::split_local_docker);
    root.read_with(cx, |r, _| {
        let t = r.active_terminal().unwrap();
        assert_eq!(t.panes.len(), 2);
        assert!(matches!(
            t.panes[1].view().map(|v| &v.kind),
            Some(ViewKind::Docker(_))
        ));
        assert_eq!(t.focused, 1);
        assert_eq!(r.tabs.len(), 1);
    });
}

#[gpui::test]
fn docker_opens_beside_the_shell(cx: &mut TestAppContext) {
    let Some(_g) = docker_setup() else { return };
    let (root, cx) = open_root(cx);
    quick_shell(&root, cx, 1);
    root.update_in(cx, Workspace::split_docker);
    root.read_with(cx, |r, _| {
        let t = r.active_terminal().unwrap();
        assert_eq!(t.panes.len(), 2);
        assert!(matches!(
            t.panes[1].view().map(|v| &v.kind),
            Some(ViewKind::Docker(_))
        ));
        assert_eq!(t.focused, 1);
        assert_eq!(r.tabs.len(), 1);
    });
}

#[gpui::test]
fn files_of_another_host_open_beside_the_shell(cx: &mut TestAppContext) {
    let Some(_g) = docker_setup() else { return };
    let (root, cx) = open_root(cx);
    quick_shell(&root, cx, 1);
    let key = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docker/keys/ed25519");
    root.update(cx, |r, _| {
        r.cfg.hosts.push(Host {
            port: 2223,
            auth: AuthMethod::Key { path: key },
            ..test_host("tester")
        })
    });
    root.update_in(cx, |r, w, cx| r.split_host(0, Open::SplitSftp, w, cx));
    wait(cx, &root, "a files pane", |r, _| {
        r.active_terminal().is_some_and(|t| t.panes.len() == 2)
    });
    root.read_with(cx, |r, _| {
        let t = r.active_terminal().unwrap();
        assert!(matches!(
            t.panes[1].view().map(|v| &v.kind),
            Some(ViewKind::Sftp(_))
        ));
        assert_eq!(r.tabs.len(), 1);
    });
}

#[gpui::test]
fn tabs_merge_into_one_split_from_the_menu(cx: &mut TestAppContext) {
    let Some(_g) = docker_setup() else { return };
    let (root, cx) = open_root(cx);
    quick_shell(&root, cx, 1);
    quick_shell(&root, cx, 2);
    let (first, second) = root.read_with(cx, |r, _| (r.tabs[0].id, r.tabs[1].id));

    // The split menu opens from the keyboard and closes with Escape.
    cx.dispatch_action(SplitMenu);
    assert!(root.read_with(cx, |r, _| matches!(r.menu, Some((Menu::Split, _)))));
    cx.simulate_keystrokes("escape");
    assert!(root.read_with(cx, |r, _| r.menu.is_none()));
    // Clicked in the tab bar, it opens under the bar at the button, clear of the window
    // buttons next to it.
    root.update_in(cx, |r, w, cx| {
        r.open_split_menu(Some(gpui::point(px(900.), px(12.))), w, cx)
    });
    let at = root
        .read_with(cx, |r, _| r.menu.as_ref().map(|(_, at)| *at))
        .unwrap();
    assert_eq!(at.x, px(900.));
    assert!(at.y >= px(TITLEBAR_H), "{at:?}");
    cx.simulate_keystrokes("escape");

    // Merging moves the second tab's pane into the first and closes the second.
    root.update_in(cx, |r, w, cx| r.merge_tab(second, first, w, cx));
    root.read_with(cx, |r, _| {
        assert_eq!(r.tabs.len(), 1);
        assert_eq!(r.tabs[0].id, first);
        assert_eq!(r.tabs[0].panes.len(), 2);
        assert_eq!(r.active, 0);
    });
    // Fill the tab up to four panes; a fifth is refused.
    for panes in 3..=4 {
        quick_shell(&root, cx, 2);
        let tab = root.read_with(cx, |r, _| r.tabs[1].id);
        root.update_in(cx, |r, w, cx| r.merge_tab(tab, first, w, cx));
        root.read_with(cx, |r, _| {
            assert_eq!(r.tabs[0].panes.len(), panes);
        });
    }
    quick_shell(&root, cx, 2);
    let tab = root.read_with(cx, |r, _| r.tabs[1].id);
    root.update_in(cx, |r, w, cx| r.merge_tab(tab, first, w, cx));
    assert!(status(&root, cx).contains("at most 4"));
    assert_eq!(root.read_with(cx, |r, _| r.tabs.len()), 2);
}

#[gpui::test]
fn login_question_is_asked_and_answered(cx: &mut TestAppContext) {
    let _g = setup();
    let (root, cx) = open_root(cx);
    cx.update(|w, _| w.activate_window());
    let modal = root.read_with(cx, |r, _| r.modal_focus.clone());
    let ask = |cx: &mut VisualTestContext| {
        let (reply, answer) = std::sync::mpsc::sync_channel(1);
        root.read_with(cx, |r, _| {
            r.code_tx
                .send(CodeRequest {
                    attempt: 7,
                    host: "bastion".into(),
                    text: "Open your authenticator app.\u{1b}[31m".into(),
                    questions: vec![Question {
                        text: "Verification code: ".into(),
                        hidden: true,
                    }],
                    reply,
                })
                .ok()
        });
        cx.run_until_parked();
        answer
    };
    let answer = ask(cx);
    // It takes the keyboard like any dialog; the server's escape sequence is not shown.
    assert!(cx.update(|w, cx| modal.contains_focused(w, cx)));
    root.read_with(cx, |r, cx| {
        let shown = r.code.as_ref().unwrap().read(cx);
        assert!(!shown.text().contains('\u{1b}'));
    });
    type_text(cx, "123456");
    cx.simulate_keystrokes("enter");
    assert_eq!(answer.try_recv(), Ok(Some(vec!["123456".to_string()])));
    assert!(root.read_with(cx, |r, _| r.code.is_none() && r.codes.is_empty()));

    // Escape cancels the login.
    let answer = ask(cx);
    cx.simulate_keystrokes("escape");
    assert_eq!(answer.try_recv(), Ok(None));

    // So does giving up on the connect it belongs to, whichever host is asking.
    let answer = ask(cx);
    root.update(cx, |r, _| r.dismiss_codes(7));
    cx.run_until_parked();
    assert_eq!(answer.try_recv(), Ok(None));
    assert!(root.read_with(cx, |r, _| r.code.is_none() && r.codes.is_empty()));
}

#[gpui::test]
fn deleting_a_jump_host_lets_its_users_connect_directly(cx: &mut TestAppContext) {
    let _g = setup();
    let (root, cx) = open_root(cx);
    let bastion = test_host("jumper");
    let inner = Host {
        name: "inner".into(),
        jump: Some(bastion.account()),
        os: None,
        logo: None,
        tags: Vec::new(),
        ..test_host("inner")
    };
    root.update_in(cx, |r, w, cx| {
        r.cfg.hosts = vec![bastion, inner];
        r.overlay = Some(Overlay::ConfirmDelete(0));
        r.answer_delete_host(true, w, cx);
    });
    root.read_with(cx, |r, _| {
        assert_eq!(r.cfg.hosts.len(), 1);
        assert_eq!(r.cfg.hosts[0].jump, None);
    });
    assert!(status(&root, cx).contains("inner now connects directly"));
}

#[test]
fn card_icon_prefers_the_picked_logo() {
    let mut h = test_host("root");
    assert_eq!(hosts::card_icon(&h, true), "server");
    h.os = Some("ubuntu".into());
    assert_eq!(hosts::card_icon(&h, true), "os/ubuntu");
    assert_eq!(hosts::card_icon(&h, false), "server");
    h.logo = Some("nixos".into());
    assert_eq!(hosts::card_icon(&h, false), "os/nixos");
    // Hand-edited values never become asset paths.
    h.logo = Some("../x".into());
    h.os = Some("../y".into());
    assert_eq!(hosts::card_icon(&h, true), "server");
}

fn named(name: &str, user: &str, group: Option<&str>, pinned: bool) -> Host {
    Host {
        name: name.into(),
        group: group.map(Into::into),
        pinned,
        ..test_host(user)
    }
}

#[test]
fn hosts_page_lists_pinned_then_groups_then_the_rest() {
    use home::{Section, sections};
    let mut hosts = vec![
        named("web", "deploy", None, false),
        named("db", "pg", Some("prod"), false),
        named("box", "root", Some("Lab"), false),
        named("main", "me", Some("prod"), true),
    ];
    assert_eq!(
        sections(&hosts, ""),
        vec![
            (Section::Pinned, vec![3]),
            (Section::Group("Lab".into()), vec![2]),
            (Section::Group("prod".into()), vec![1]),
            (Section::Other, vec![0]),
        ]
    );
    // The search goes by name, user@host and group, ignoring case.
    assert_eq!(sections(&hosts, " WEB "), vec![(Section::Other, vec![0])]);
    assert_eq!(
        sections(&hosts, "pg@127"),
        vec![(Section::Group("prod".into()), vec![1])]
    );
    assert_eq!(
        sections(&hosts, "prod"),
        vec![
            (Section::Pinned, vec![3]),
            (Section::Group("prod".into()), vec![1])
        ]
    );
    assert!(sections(&hosts, "nothing").is_empty());
    hosts[0].tags = vec!["Staging".into()];
    assert_eq!(sections(&hosts, "stag"), vec![(Section::Other, vec![0])]);
}

#[test]
fn hosts_move_only_within_their_section() {
    use home::move_host;
    let mut hosts = vec![
        named("a", "a", None, false),
        named("b", "b", Some("prod"), false),
        named("c", "c", None, false),
        named("d", "d", None, false),
    ];
    let names = |hosts: &[Host]| hosts.iter().map(|h| h.name.clone()).collect::<Vec<_>>();
    assert!(move_host(&mut hosts, 3, 0));
    assert_eq!(names(&hosts), ["d", "a", "b", "c"]);
    assert!(move_host(&mut hosts, 0, 3));
    assert_eq!(names(&hosts), ["a", "b", "c", "d"]);
    assert!(!move_host(&mut hosts, 0, 1));
    assert!(!move_host(&mut hosts, 2, 2));
    assert!(!move_host(&mut hosts, 0, 9));
    assert_eq!(names(&hosts), ["a", "b", "c", "d"]);
}

#[test]
fn folded_folders_hide_their_hosts_until_a_search() {
    use home::{Section, is_folded, listed, sections};
    let hosts = vec![
        named("web", "deploy", None, false),
        named("db", "pg", Some("prod"), false),
        named("main", "me", Some("prod"), true),
    ];
    let folded = HashSet::from(["prod".to_string()]);
    let all = sections(&hosts, "");
    assert!(is_folded(&Section::Group("prod".into()), &folded, ""));
    // The pinned host of a folded folder stays listed.
    assert_eq!(listed(&all, &folded, ""), vec![2, 0]);
    assert_eq!(listed(&all, &HashSet::new(), ""), vec![2, 1, 0]);
    // A search shows what matches inside a folded folder.
    assert!(!is_folded(&Section::Group("prod".into()), &folded, "db"));
    assert_eq!(listed(&sections(&hosts, "db"), &folded, "db"), vec![1]);
}

#[gpui::test]
fn keyboard_skips_hosts_in_folded_folders(cx: &mut TestAppContext) {
    let _g = setup();
    let (root, cx) = open_root(cx);
    root.update(cx, |r, cx| {
        r.cfg.hosts = vec![
            named("a", "a", Some("lab"), false),
            named("b", "b", None, false),
        ];
        r.folded.insert("lab".into());
        cx.notify();
    });
    let picked = |cx: &mut VisualTestContext| {
        root.read_with(cx, |r, cx| {
            let shown = r.shown(cx);
            home::pick(&r.cfg.hosts, &shown, r.selected.as_deref())
        })
    };
    assert_eq!(root.read_with(cx, Workspace::shown), vec![1]);
    assert_eq!(picked(cx), Some(1));
    cx.simulate_keystrokes("up");
    assert_eq!(picked(cx), Some(1));
    root.update(cx, |r, _| r.folded.clear());
    cx.simulate_keystrokes("up");
    assert_eq!(picked(cx), Some(0));
}

#[test]
fn folder_names_are_masked_with_host_names() {
    let _g = setup();
    let hosts = [named("web", "deploy", Some("acme-corp"), false)];
    refresh_privacy_tokens(hosts.iter());
    privacy::configure(&Settings {
        hide_sensitive: Some(true),
        mask_names: Some(true),
        ..Default::default()
    });
    let shown = privacy::redact("acme-corp").into_owned();
    privacy::configure(&Settings::default());
    assert_eq!(shown, privacy::mask());
}

#[test]
fn picked_host_follows_its_account() {
    let mut hosts = vec![
        named("a", "a", None, false),
        named("b", "b", None, false),
        named("c", "c", None, false),
    ];
    let b = hosts[1].account();
    assert_eq!(home::pick(&hosts, &[0, 1, 2], Some(&b)), Some(1));
    // Deleting a host before it moves its index, not the pick.
    hosts.remove(0);
    assert_eq!(home::pick(&hosts, &[0, 1], Some(&b)), Some(0));
    // A picked host that is gone or filtered out falls back to the first one listed.
    hosts.remove(0);
    assert_eq!(home::pick(&hosts, &[0], Some(&b)), Some(0));
    assert_eq!(home::pick(&hosts, &[], Some(&b)), None);
}

#[gpui::test]
fn hosts_page_by_keyboard(cx: &mut TestAppContext) {
    let _g = setup();
    let (root, cx) = open_root(cx);
    root.update(cx, |r, cx| {
        r.cfg.hosts = vec![named("a", "a", None, false), named("b", "b", None, false)];
        cx.notify();
    });
    let picked = |cx: &mut VisualTestContext| {
        root.read_with(cx, |r, cx| {
            let shown = r.shown(cx);
            home::pick(&r.cfg.hosts, &shown, r.selected.as_deref())
        })
    };
    assert_eq!(picked(cx), Some(0));
    cx.simulate_keystrokes("down");
    assert_eq!(picked(cx), Some(1));
    cx.simulate_keystrokes("down");
    assert_eq!(picked(cx), Some(1));
    cx.simulate_keystrokes("up");
    assert_eq!(picked(cx), Some(0));

    // Typing searches; Escape clears it.
    root.update_in(cx, |r, w, cx| r.show_page(Page::Home, w, cx));
    type_text(cx, "b@");
    assert_eq!(picked(cx), Some(1));
    cx.simulate_keystrokes("escape");
    assert!(root.read_with(cx, |r, cx| r.search.read(cx).value().is_empty()));
    // Enter with no host matching quick connects to what was typed.
    type_text(cx, "me@nowhere");
    assert_eq!(picked(cx), None);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(
        root.read_with(cx, |r, cx| matches!(r.overlay, Some(Overlay::Quick(_)))
            && r.search.read(cx).value().is_empty())
    );

    // Tabs opened for a host are listed with it.
    let b = root.read_with(cx, |r, _| r.cfg.hosts[1].account());
    root.update_in(cx, |r, w, cx| {
        let view = cx.new(|cx| LogView::new(Backend::Local, "x".into(), cx));
        r.open_view(
            "x".into(),
            ViewKind::Logs(view),
            Some(b.clone()),
            None,
            w,
            cx,
        );
    });
    assert_eq!(
        root.read_with(cx, |r, _| home::tabs_of(&r.tabs, &b)),
        vec![0]
    );
    assert!(root.read_with(cx, |r, _| home::tabs_of(&r.tabs, "x@y:22").is_empty()));
}

#[gpui::test]
fn hosts_page_click_picks_wide_and_opens_narrow(cx: &mut TestAppContext) {
    let _g = setup();
    let (root, cx) = open_root(cx);
    root.update(cx, |r, cx| {
        r.cfg.hosts = vec![named("a", "a", None, false), named("b", "b", None, false)];
        cx.notify();
    });
    cx.run_until_parked();
    // The second row, below the search field.
    let row_b = gpui::point(px(100.), px(130.));
    cx.simulate_click(row_b, gpui::Modifiers::default());
    let b = root.read_with(cx, |r, _| r.cfg.hosts[1].account());
    assert_eq!(root.read_with(cx, |r, _| r.selected.clone()), Some(b));
    assert!(root.read_with(cx, |r, _| r.pending.is_empty() && !r.modal_open()));

    // Narrow, the same click goes straight to connecting.
    root.update(cx, |r, _| r.selected = None);
    cx.simulate_resize(size(px(500.), px(900.)));
    cx.simulate_click(row_b, gpui::Modifiers::default());
    cx.run_until_parked();
    assert!(root.read_with(cx, |r, _| r.selected.is_none()
        && (!r.pending.is_empty() || r.modal_open() || r.status.is_some())));
}

#[gpui::test]
fn a_narrow_empty_hosts_page_offers_to_add_one(cx: &mut TestAppContext) {
    let _g = setup();
    let (root, cx) = open_root(cx);
    root.update(cx, |r, cx| {
        r.cfg.hosts.clear();
        cx.notify();
    });
    cx.simulate_resize(size(px(390.), px(800.)));
    cx.run_until_parked();
    assert!(cx.debug_bounds("first-host").is_some());
}

#[gpui::test]
fn a_field_below_the_fold_of_a_dialog_scrolls_into_view(cx: &mut TestAppContext) {
    let _g = setup();
    let (root, cx) = open_root(cx);
    cx.simulate_resize(size(px(390.), px(300.)));
    root.update_in(cx, |r, w, cx| r.open_form(None, w, cx));
    wait(cx, &root, "the form", |r, _| {
        matches!(r.overlay, Some(Overlay::Form(_)))
    });
    let offset =
        |cx: &mut VisualTestContext| root.read_with(cx, |r, _| r.overlay_scroll.offset().y);
    assert_eq!(offset(cx), px(0.));
    // Tab on to the fields lower in the form, out of sight in a window this short.
    for _ in 0..8 {
        cx.simulate_keystrokes("tab");
    }
    cx.run_until_parked();
    assert!(
        offset(cx) < px(0.),
        "the form did not scroll to the focused field"
    );
}

#[gpui::test]
fn host_list_menus(cx: &mut TestAppContext) {
    let _g = setup();
    let (root, cx) = open_root(cx);
    root.update(cx, |r, cx| {
        r.cfg.hosts = vec![named("a", "a", None, false)];
        cx.notify();
    });
    cx.run_until_parked();
    let right_click = |cx: &mut VisualTestContext, y: f32| {
        cx.simulate_event(gpui::MouseDownEvent {
            position: gpui::point(px(100.), px(y)),
            modifiers: gpui::Modifiers::default(),
            button: gpui::MouseButton::Right,
            click_count: 1,
            first_mouse: false,
        });
    };
    let menu = |cx: &mut VisualTestContext| {
        root.read_with(cx, |r, _| match &r.menu {
            Some((Menu::Hosts(a), _)) => Some(a.clone()),
            _ => None,
        })
    };
    // On a host it is that host's menu, and Escape closes it.
    right_click(cx, 90.);
    let account = root.read_with(cx, |r, _| r.cfg.hosts[0].account());
    assert_eq!(menu(cx), Some(Some(account)));
    cx.simulate_keystrokes("escape");
    assert_eq!(menu(cx), None);
    // Its pin item pins the host and closes the menu.
    right_click(cx, 90.);
    cx.simulate_click(gpui::point(px(130.), px(230.)), gpui::Modifiers::default());
    cx.run_until_parked();
    assert!(root.read_with(cx, |r, _| r.menu.is_none() && r.cfg.hosts[0].pinned));
    // Below the hosts it only adds a host.
    right_click(cx, 500.);
    assert_eq!(menu(cx), Some(None));
    cx.simulate_click(gpui::point(px(130.), px(514.)), gpui::Modifiers::default());
    cx.run_until_parked();
    assert!(root.read_with(cx, |r, _| r.menu.is_none()
        && matches!(r.overlay, Some(Overlay::Form(_)))));
}

#[gpui::test]
fn zoom_changes_the_terminal_font_size(cx: &mut TestAppContext) {
    let _g = setup();
    let (_root, cx) = open_root(cx);
    let size = || crate::prefs::get().terminal_font_size;
    cx.dispatch_action(ZoomIn);
    assert_eq!(size(), Some(14.));
    cx.dispatch_action(ZoomOut);
    cx.dispatch_action(ZoomOut);
    assert_eq!(size(), Some(12.));
    cx.dispatch_action(ResetZoom);
    assert_eq!(size(), None);
}

#[gpui::test]
fn settings_messages_show_in_the_status_line(cx: &mut TestAppContext) {
    let _g = setup();
    let (root, cx) = open_root(cx);
    root.update_in(cx, Workspace::open_settings);
    let settings = root.read_with(cx, |r, _| r.settings.clone().unwrap());
    settings.update(cx, |_, cx| {
        cx.emit(SettingsEvent::Notify("Wiz is up to date.".into(), false))
    });
    cx.run_until_parked();
    assert_eq!(status(&root, cx), "Wiz is up to date.");
}

#[gpui::test]
fn a_hosts_forwards_start_with_it_and_a_taken_port_is_reported(cx: &mut TestAppContext) {
    let Some(_g) = docker_setup() else { return };
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let taken_port = taken.local_addr().unwrap().port();
    let free = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut host = test_host("tester");
    host.forwards =
        Forward::parse_list(&format!("L{free}:127.0.0.1:22, L{taken_port}:127.0.0.1:22")).unwrap();
    let (root, cx) = open_root(cx);
    root.update_in(cx, |r, w, cx| {
        r.cfg.hosts.push(host.clone());
        let creds = Credentials::Password(Secret::new("hunter2").unwrap());
        r.connect(host, Some(creds), Open::Shell, w, cx);
    });
    wait(cx, &root, "the forward error", |r, _| {
        r.status
            .as_ref()
            .is_some_and(|s| s.message.contains("can't forward port"))
    });
    assert!(status(&root, cx).contains(&taken_port.to_string()));
    let mut sock = std::net::TcpStream::connect(("127.0.0.1", free)).unwrap();
    let mut banner = [0u8; 7];
    std::io::Read::read_exact(&mut sock, &mut banner).unwrap();
    assert_eq!(&banner, b"SSH-2.0");
}

#[gpui::test]
fn a_signal_from_the_tab_menu_ends_the_remote_shell(cx: &mut TestAppContext) {
    let Some(_g) = docker_setup() else { return };
    let (root, cx) = open_root(cx);
    cx.dispatch_action(QuickConnect);
    type_text(cx, "tester@127.0.0.1:2222");
    cx.simulate_keystrokes("tab");
    type_text(cx, "hunter2");
    cx.simulate_keystrokes("enter");
    wait(cx, &root, "the quick connect shell", |r, _| {
        r.active_terminal().is_some()
    });
    let id = root.read_with(cx, |r, _| r.tabs[0].id);
    root.update_in(cx, |r, w, cx| {
        r.open_menu(Menu::Tab(id), gpui::point(px(100.), px(100.)), w, cx)
    });
    cx.run_until_parked();
    // Rows: pin, rename, duplicate, then "Send signal".
    cx.simulate_click(gpui::point(px(150.), px(195.)), gpui::Modifiers::none());
    assert!(root.read_with(cx, |r, _| matches!(r.menu, Some((Menu::Signals(_), _)))));
    // The first signal is hang up, which ends the login shell.
    cx.simulate_click(gpui::point(px(150.), px(117.)), gpui::Modifiers::none());
    assert!(root.read_with(cx, |r, _| r.menu.is_none()));
    // The app looks for 5 s whether the connection dropped before closing the tab.
    for _ in 0..200 {
        cx.executor().advance_clock(Duration::from_millis(250));
        cx.run_until_parked();
        if root.read_with(cx, |r, _| r.tabs.is_empty()) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("the shell kept running");
}

#[gpui::test]
fn terminals_saved_before_an_update_come_back_with_their_content(cx: &mut TestAppContext) {
    use wiz_core::restore::{
        self, Group as SavedGroup, Pane as SavedPane, Snapshot, Tab as SavedTab,
    };
    let _g = setup();
    let saved = Snapshot {
        tabs: vec![
            SavedTab {
                layout: None,
                label: "Local".into(),
                name: Some("build".into()),
                pinned: true,
                group: None,
                panes: vec![SavedPane {
                    account: String::new(),
                    command: None,
                    content: "\x1b[0;31mbefore the update\x1b[0m".into(),
                }],
            },
            SavedTab {
                layout: None,
                label: "Local".into(),
                name: None,
                pinned: false,
                group: Some(0),
                panes: vec![SavedPane {
                    account: String::new(),
                    command: None,
                    content: String::new(),
                }],
            },
        ],
        active: 0,
        groups: vec![SavedGroup {
            name: "prod".into(),
            color: 3,
            collapsed: true,
        }],
    };
    let key = DataKey::current().unwrap();
    restore::save(&saved, &key).unwrap();
    let (root, cx) = open_root(cx);
    let content = |root: &Entity<Workspace>, cx: &mut VisualTestContext| {
        root.read_with(cx, |r, cx| {
            r.active_terminal()
                .and_then(Tab::focused_shell)
                .map(|p| p.view.read(cx).content())
                .unwrap_or_default()
        })
    };
    wait(cx, &root, "the restored tab", |r, _| {
        r.active_terminal().is_some()
    });
    root.read_with(cx, |r, _| {
        assert!(r.tabs[0].pinned);
        assert_eq!(r.tabs[0].name.as_deref(), Some("build"));
        assert_eq!(r.groups.len(), 1);
        assert_eq!(r.groups[0].name.as_ref(), "prod");
        assert!(r.groups[0].collapsed);
        assert_eq!(r.tabs[1].group, Some(r.groups[0].id));
    });
    assert_eq!(restore::take(&key), None, "read once");
    // The new local shell prints its prompt under the old content, which stays.
    for _ in 0..200 {
        let text = content(&root, cx);
        let after = text.split("before the update").nth(1).unwrap_or_default();
        if !after.trim().is_empty() {
            break;
        }
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(25));
    }
    let text = content(&root, cx);
    assert!(text.starts_with("\x1b[0;31mbefore the update"), "{text:?}");
    let after = text.split("before the update").nth(1).unwrap_or_default();
    assert!(!after.trim().is_empty(), "no shell attached: {text:?}");

    restore::save(&root.read_with(cx, Workspace::snapshot), &key).unwrap();
    let again = restore::take(&key).unwrap();
    assert_eq!(again.tabs.len(), 2);
    assert_eq!(again.tabs[0].name.as_deref(), Some("build"));
    assert_eq!(again.tabs[1].group, Some(0));
    assert_eq!(again.groups[0].name, "prod");
    assert!(again.tabs[0].panes[0].content.contains("before the update"));
}

#[gpui::test]
fn stopping_a_desktop_asks_first_then_ends_it_on_the_server(cx: &mut TestAppContext) {
    let Some(_g) = docker_setup() else { return };
    let creds = || Credentials::Password(Secret::new("hunter2").unwrap());
    let probe = runtime::rt()
        .block_on(async {
            let dir = wiz_core::config_dir().unwrap().join("probe_known_hosts");
            let verifier = HostKeyVerifier {
                known_hosts: dir,
                prompt: Arc::new(TrustAll),
                names: DataKey::current()?,
            };
            let c = Connection::connect(&test_host("tester"), &creds(), verifier).await?;
            wiz_core::desktop::stop(&c).await?;
            Ok::<_, wiz_core::Error>(c)
        })
        .unwrap();
    let running = || {
        runtime::rt()
            .block_on(probe.exec("pgrep Xvnc >/dev/null && echo yes || echo no"))
            .unwrap()
            .stdout_str()
            .trim()
            == "yes"
    };
    let (root, cx) = open_root(cx);
    root.update_in(cx, |r, w, cx| {
        r.cfg.hosts.push(test_host("tester"));
        r.connect(test_host("tester"), Some(creds()), Open::Desktop, w, cx);
    });
    let shown = |r: &Workspace, cx: &App| matches!(r.tabs.first().and_then(Tab::single_view), Some(ViewKind::Desktop(v)) if v.read(cx).is_shown());
    wait(cx, &root, "the desktop", shown);
    assert!(running(), "the desktop never started");
    root.update_in(cx, |r, w, cx| r.close_tab(0, w, cx));
    cx.run_until_parked();
    assert!(root.read_with(cx, |r, _| r.tabs.is_empty()));
    assert!(running(), "closing the tab stopped it");
    root.update_in(cx, |r, w, cx| {
        r.connect(test_host("tester"), Some(creds()), Open::Desktop, w, cx);
    });
    wait(cx, &root, "the reopened desktop", shown);
    let answer = |cx: &mut VisualTestContext, key: &str| {
        root.update_in(cx, |r, w, cx| {
            r.overlay = Some(Overlay::ConfirmStopDesktop(r.tabs[0].id));
            w.focus(&r.focus, cx);
            cx.notify();
        });
        cx.simulate_keystrokes(key);
        assert!(root.read_with(cx, |r, _| r.overlay.is_none()));
    };
    answer(cx, "escape");
    assert!(running(), "Cancel stopped it");
    answer(cx, "enter");
    wait(cx, &root, "the desktop to stop", |_, _| !running());
}

struct TrustAll;
impl TrustPrompt for TrustAll {
    fn trust_new_host(&self, _: &str, _: u16, _: &str) -> bool {
        true
    }
}

#[gpui::test]
fn terminal_only_hides_the_bar_while_a_tab_is_open(cx: &mut TestAppContext) {
    let _g = setup();
    let (root, cx) = open_root(cx);
    let height = |cx: &mut VisualTestContext| {
        root.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        root.read_with(cx, |r, _| r.content_bounds.get().0.size.height)
    };
    logs_tab(&root, cx, "a");
    assert_eq!(height(cx), px(900. - TITLEBAR_H));
    crate::prefs::update(|s| s.hide_chrome = Some(true)).unwrap();
    assert_eq!(height(cx), px(900.));
    cx.dispatch_action(OpenSettings);
    assert_eq!(height(cx), px(900. - TITLEBAR_H));
    cx.dispatch_action(OpenSettings);
    assert_eq!(height(cx), px(900.));
}

#[gpui::test]
fn a_desktop_in_full_screen_hides_the_bar(cx: &mut TestAppContext) {
    let _g = setup();
    // A locked file store answers at once, without a Keychain prompt.
    crate::prefs::update(|s| s.secret_store = Some("file".into())).unwrap();
    let (root, cx) = open_root(cx);
    let height = |cx: &mut VisualTestContext| {
        root.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        root.read_with(cx, |r, _| r.content_bounds.get().0.size.height)
    };
    logs_tab(&root, cx, "a");
    root.update_in(cx, |r, w, cx| r.open_rdp_tab(&rdp_host(), None, w, cx));
    assert_eq!(height(cx), px(900. - TITLEBAR_H));
    cx.dispatch_action(ToggleFullScreen);
    assert_eq!(height(cx), px(900.));
    root.update_in(cx, |r, w, cx| r.select_tab(0, w, cx));
    assert_eq!(height(cx), px(900. - TITLEBAR_H));
    root.update_in(cx, |r, w, cx| r.select_tab(1, w, cx));
    cx.dispatch_action(ToggleFullScreen);
    assert_eq!(height(cx), px(900. - TITLEBAR_H));

    // The tab bar has a full screen button only while a desktop is in front.
    let button = cx
        .debug_bounds("full-screen-btn")
        .expect("no full screen button");
    cx.simulate_click(button.center(), gpui::Modifiers::default());
    assert_eq!(height(cx), px(900.));
    cx.dispatch_action(ToggleFullScreen);
    root.update_in(cx, |r, w, cx| r.select_tab(0, w, cx));
    height(cx);
    assert!(cx.debug_bounds("full-screen-btn").is_none());
}

fn rdp_host() -> Host {
    Host {
        name: "windows".into(),
        port: 3389,
        protocol: Protocol::Rdp,
        ..test_host("tester")
    }
}

#[gpui::test]
fn an_rdp_host_behind_a_jump_host_connects_only_the_jump_host(cx: &mut TestAppContext) {
    let _g = setup();
    let (root, cx) = open_root(cx);
    let jump = Host {
        auth: AuthMethod::Agent,
        ..test_host("jumper")
    };
    let rdp = Host {
        jump: Some(jump.account()),
        ..rdp_host()
    };
    root.update_in(cx, |r, w, cx| {
        r.cfg.hosts = vec![jump.clone(), rdp.clone()];
        r.open_host(1, Open::Shell, w, cx);
    });
    root.read_with(cx, |r, _| {
        let pending: Vec<_> = r.pending.iter().map(|p| p.account.clone()).collect();
        assert_eq!(pending, [jump.account()]);
        assert!(r.tabs.is_empty());
    });

    // A jump host that is itself an RDP host can't carry it.
    let bad = Host {
        jump: Some(rdp.account()),
        name: "behind".into(),
        port: 3390,
        ..rdp_host()
    };
    root.update_in(cx, |r, w, cx| {
        r.cfg.hosts.push(bad.clone());
        r.open_host(2, Open::Shell, w, cx);
    });
    assert!(
        status(&root, cx).contains("must be an SSH host"),
        "{}",
        status(&root, cx)
    );
}

#[gpui::test]
fn an_rdp_host_opens_its_desktop_directly_and_through_a_jump_host(cx: &mut TestAppContext) {
    let Some(_g) = docker_setup() else { return };
    let jump = Host {
        port: 2225,
        ..test_host("tester")
    };
    let rdp = rdp_host();
    for h in [&jump, &rdp] {
        secrets::set(Kind::Password, &h.account(), "hunter2").unwrap();
    }
    let tunnelled = Host {
        name: "tunnelled".into(),
        jump: Some(jump.account()),
        ..rdp.clone()
    };
    let (root, cx) = open_root(cx);
    root.update_in(cx, |r, _, _| r.cfg.hosts = vec![jump, rdp, tunnelled]);
    let shown = |r: &Workspace, cx: &App, ix: usize| {
        let Some(ViewKind::Desktop(v)) = r.tabs.get(ix).and_then(Tab::single_view) else {
            return false;
        };
        let v = v.read(cx);
        assert!(!v.can_stop());
        v.is_shown()
    };
    root.update_in(cx, |r, w, cx| r.open_host(1, Open::Shell, w, cx));
    wait(cx, &root, "the RDP desktop", |r, cx| shown(r, cx, 0));
    root.update_in(cx, |r, w, cx| r.open_host(2, Open::Shell, w, cx));
    wait(cx, &root, "the tunnelled RDP desktop", |r, cx| {
        shown(r, cx, 1)
    });
    assert!(
        root.read_with(cx, |r, _| r.tabs[1].label.contains("tunnelled")),
        "the desktop went to the wrong tab"
    );
    let known = std::fs::read_to_string(CertVerifier::default_path().unwrap()).unwrap();
    assert_eq!(known.lines().count(), 1, "{known}");
}

#[cfg(unix)]
#[gpui::test]
fn reopen_preserves_split_order_focus_and_sizes(cx: &mut TestAppContext) {
    let _g = setup();
    let (root, cx) = open_root(cx);
    root.update_in(cx, |r, w, cx| r.open_local_shell(None, None, w, cx));
    wait(cx, &root, "a local tab", |r, _| r.tabs.len() == 1);
    cx.dispatch_action(SplitUp);
    wait(cx, &root, "a split", |r, _| r.tabs[0].panes.len() == 2);
    root.update_in(cx, |r, w, cx| {
        let t = &mut r.tabs[0];
        t.rows[0] = vec![Spring::new(0.3), Spring::new(0.7)];
        t.name = Some("build".into());
        r.close_tab(0, w, cx);
        assert!(r.tabs.is_empty());
    });
    cx.dispatch_action(ReopenTab);
    cx.run_until_parked();
    root.read_with(cx, |r, cx| {
        let tab = r.active_terminal().unwrap();
        assert_eq!(tab.name.as_deref(), Some("build"));
        assert_eq!(tab.layout, [vec![1, 0]]);
        assert_eq!(tab.focused, 1);
        assert_eq!(tab.rows[0][0].target, 0.3);
        assert!(r.closed.is_empty());
        let snapshot = r.snapshot(cx);
        let layout = snapshot.tabs[0].layout.as_ref().unwrap();
        assert_eq!(layout.heights, [vec![0.3, 0.7]]);
        assert_eq!(layout.columns, tab.layout);
    });
}

#[cfg(unix)]
#[gpui::test]
fn restore_on_quit_is_opt_in_and_encrypted(cx: &mut TestAppContext) {
    let _g = setup();
    assert!(!crate::prefs::get().restore_sessions());
    let (root, cx) = open_root(cx);
    root.update_in(cx, |r, w, cx| r.open_local_shell(None, None, w, cx));
    wait(cx, &root, "a local tab", |r, _| {
        r.tabs.len() == 1 && matches!(r.hosts_state, HostsState::Ready(_))
    });
    crate::prefs::update(|s| s.restore_sessions = Some(true)).unwrap();
    root.update_in(cx, Workspace::request_quit);
    let path = wiz_core::config_dir().unwrap().join("restore.enc");
    assert!(!path.exists());
    root.update(cx, Workspace::close_all_and_quit);
    cx.run_until_parked();
    let key = DataKey::current().unwrap();
    let saved = wiz_core::restore::take(&key).unwrap();
    assert_eq!(saved.tabs.len(), 1);
    assert!(saved.tabs[0].panes[0].account.is_empty());
}
