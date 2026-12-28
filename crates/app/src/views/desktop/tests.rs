//! Remote desktop input and connection tests.

use gpui::{Entity, TestAppContext, VisualTestContext};
use wiz_core::config::{AuthMethod, Host, Protocol};
use wiz_core::hostkey::{HostKeyVerifier, TrustPrompt};
use wiz_core::session::Credentials;

use super::*;

struct TrustAll;
impl TrustPrompt for TrustAll {
    fn trust_new_host(&self, _: &str, _: u16, _: &str) -> bool {
        true
    }
}

/// The docker key server (`docker/`).
fn connect_host() -> Host {
    Host::new("t", "127.0.0.1", 2223, "tester", AuthMethod::Agent)
}

/// A connection to the docker key server.
fn connect(dir: &tempfile::TempDir) -> Arc<Connection> {
    let host = connect_host();
    let creds = Credentials::Key {
        path: std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../docker/keys/ed25519"),
        passphrase: None,
    };
    let verifier = HostKeyVerifier {
        known_hosts: dir.path().join("host_keys"),
        prompt: Arc::new(TrustAll),
        names: secrets::DataKey::generate().unwrap(),
    };
    let conn = runtime::rt()
        .block_on(Connection::connect(&host, &creds, verifier))
        .unwrap();
    Arc::new(conn)
}

fn docker() -> bool {
    let on = std::env::var("WIZ_DOCKER_TESTS").is_ok();
    if !on {
        eprintln!("skipped (set WIZ_DOCKER_TESTS=1)");
    }
    on
}

/// An RDP tab showing a desktop, and what it sends the server.
fn rdp_view(cx: &mut TestAppContext) -> (&mut VisualTestContext, mpsc::Receiver<Input>) {
    let dir = tempfile::tempdir().unwrap();
    let source = Source::Rdp {
        host: Box::new(Host {
            port: 3389,
            protocol: Protocol::Rdp,
            ..connect_host()
        }),
        via: None,
        certs: CertVerifier {
            path: dir.path().join("rdp_certificates"),
            prompt: Arc::new(TrustAll),
            names: secrets::DataKey::generate().unwrap(),
        },
    };
    let (tx, rx) = mpsc::channel(64);
    let (view, cx) = cx.add_window_view(|window, cx| {
        let mut v = DesktopView::new(source, window, cx);
        v.state = State::Shown {
            frame: Arc::default(),
            input: tx,
        };
        v
    });
    view.update_in(cx, |v, window, cx| window.focus(&v.focus, cx));
    cx.run_until_parked();
    (cx, rx)
}

/// Key presses sent, by keysym name, `+` for down and `-` for up.
fn keys_sent(rx: &mut mpsc::Receiver<Input>) -> Vec<String> {
    let names = [
        "shift", "control", "alt", "home", "left", "v", "c", "k", "escape",
    ];
    std::iter::from_fn(|| rx.try_recv().ok())
        .filter_map(|i| match i {
            Input::Key { keysym, down } => {
                let name = names
                    .into_iter()
                    .find(|n| desktop::keysym(n, None) == Some(keysym))?;
                Some(format!("{}{name}", if down { "+" } else { "-" }))
            }
            Input::Clipboard(text) => Some(format!("clipboard {text}")),
            _ => None,
        })
        .collect()
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn mac_shortcuts_reach_an_rdp_desktop_as_windows_ones(cx: &mut TestAppContext) {
    let _g = crate::testing::GLOBALS
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let (cx, mut rx) = rdp_view(cx);
    cx.simulate_keystrokes("cmd-c");
    assert_eq!(keys_sent(&mut rx), ["+control", "+c", "-c", "-control"]);
    // Option is Alt on the server, let go around the word jump.
    cx.simulate_modifiers_change(Modifiers::alt());
    cx.simulate_keystrokes("alt-left");
    cx.simulate_modifiers_change(Modifiers::default());
    let sent = keys_sent(&mut rx);
    let jump = [
        "+alt", "-alt", "+control", "+left", "-left", "-control", "+alt", "-alt",
    ];
    assert_eq!(sent, jump);
    // Shift held selects to the line start: it stays down.
    cx.simulate_modifiers_change(Modifiers::command_shift());
    cx.simulate_keystrokes("cmd-shift-left");
    cx.simulate_modifiers_change(Modifiers::default());
    assert_eq!(keys_sent(&mut rx), ["+shift", "+home", "-home", "-shift"]);
    // Wiz's own shortcut stays Wiz's.
    cx.simulate_keystrokes("cmd-k");
    assert!(keys_sent(&mut rx).is_empty());
    cx.write_to_clipboard(ClipboardItem::new_string("hi".into()));
    cx.simulate_keystrokes("cmd-v");
    assert_eq!(
        keys_sent(&mut rx),
        ["clipboard hi", "+control", "+v", "-v", "-control"]
    );
}

#[gpui::test]
fn escape_twice_leaves_full_screen(cx: &mut TestAppContext) {
    let _g = crate::testing::GLOBALS
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let (cx, mut rx) = rdp_view(cx);
    cx.simulate_keystrokes("escape escape");
    assert_eq!(keys_sent(&mut rx), ["+escape", "+escape"]);
    cx.update(|w, _| w.toggle_fullscreen());
    cx.simulate_keystrokes("escape");
    assert!(cx.update(|w, _| w.is_fullscreen()));
    assert_eq!(keys_sent(&mut rx), ["+escape"]);
    cx.simulate_keystrokes("escape");
    assert!(!cx.update(|w, _| w.is_fullscreen()));
    assert!(keys_sent(&mut rx).is_empty());
}

#[gpui::test]
fn a_disconnect_leaves_full_screen(cx: &mut TestAppContext) {
    let _g = crate::testing::GLOBALS
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let (cx, _rx) = rdp_view(cx);
    let view = cx.update(|w, _| w.root::<DesktopView>().flatten()).unwrap();
    cx.update(|w, _| w.toggle_fullscreen());
    view.update(cx, |v, cx| v.on_event(Event::Closed(None), cx));
    cx.run_until_parked();
    assert!(!cx.update(|w, _| w.is_fullscreen()));
}

#[gpui::test]
fn keys_reach_the_desktop(cx: &mut TestAppContext) {
    if !docker() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let conn = connect(&dir);
    let (tx, mut rx) = mpsc::channel(64);
    let (view, cx) = cx.add_window_view(|window, cx| {
        let mut v = DesktopView::new(Source::Xvnc(conn), window, cx);
        v.state = State::Shown {
            frame: Arc::default(),
            input: tx,
        };
        v
    });
    view.update_in(cx, |v, window, cx| window.focus(&v.focus, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("a");
    let got: Vec<Input> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
    assert!(
        got.contains(&Input::Key {
            keysym: 0x61,
            down: true
        }),
        "{got:?}"
    );
}

#[gpui::test]
fn the_paste_shortcut_hands_over_the_clipboard_and_presses_shift_insert(cx: &mut TestAppContext) {
    if !docker() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let conn = connect(&dir);
    let (tx, mut rx) = mpsc::channel(64);
    let (view, cx) = cx.add_window_view(|window, cx| {
        let mut v = DesktopView::new(Source::Xvnc(conn), window, cx);
        v.state = State::Shown {
            frame: Arc::default(),
            input: tx,
        };
        v
    });
    view.update_in(cx, |v, window, cx| window.focus(&v.focus, cx));
    cx.run_until_parked();
    while rx.try_recv().is_ok() {}
    cx.write_to_clipboard(ClipboardItem::new_string("echo hi".into()));
    #[cfg(target_os = "macos")]
    cx.simulate_keystrokes("cmd-v");
    #[cfg(not(target_os = "macos"))]
    cx.simulate_keystrokes("ctrl-shift-v");
    let got: Vec<Input> = std::iter::from_fn(|| rx.try_recv().ok())
        .filter(|i| !matches!(i, Input::Resize { .. }))
        .collect();
    let key = |name: &str, down: bool| Input::Key {
        keysym: desktop::keysym(name, None).unwrap(),
        down,
    };
    let at = |i: &Input| got.iter().position(|g| g == i).unwrap_or(usize::MAX);
    assert!(
        at(&Input::Clipboard("echo hi".into())) < at(&key("insert", true)),
        "{got:?}"
    );
    assert!(got.contains(&key("insert", false)), "{got:?}");
    assert!(
        !got.contains(&Input::Key {
            keysym: 0x76,
            down: true
        }),
        "{got:?}"
    );
    // Control never stays down around Insert.
    let last_ctrl = got.iter().rposition(|g| {
        matches!(g, Input::Key { keysym, .. } if *keysym == desktop::keysym("control", None).unwrap())
    });
    if let Some(i) = last_ctrl {
        assert!(i < at(&key("insert", true)) || i > at(&key("insert", false)));
    }
}

#[gpui::test]
fn the_desktop_shows_at_the_size_of_the_tab(cx: &mut TestAppContext) {
    if !docker() {
        return;
    }
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let conn = connect(&dir);
    // A desktop left running would keep its old size.
    runtime::rt().block_on(desktop::stop(&conn)).unwrap();
    let (view, cx) =
        cx.add_window_view(|window, cx| DesktopView::new(Source::Xvnc(conn.clone()), window, cx));
    cx.simulate_resize(size(px(900.), px(630.)));
    let shown = |view: &Entity<DesktopView>, cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| match &v.state {
            State::Shown { frame, .. } => {
                let f = frame.lock().unwrap_or_else(PoisonError::into_inner);
                Some((f.width, f.height, f.pixels.chunks(4).all(|p| p[3] == 255)))
            }
            State::Ended(why) => panic!("{why}"),
            _ => None,
        })
    };
    let mut last = None;
    for _ in 0..300 {
        cx.run_until_parked();
        last = shown(&view, cx);
        if last == Some((900, 630, true)) {
            break;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    assert_eq!(last, Some((900, 630, true)));
    assert!(view.read_with(cx, |v, _| v.image.is_some()));
    runtime::rt().block_on(desktop::stop(&conn)).unwrap();
}
