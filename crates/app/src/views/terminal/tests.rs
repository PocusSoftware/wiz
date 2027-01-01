//! Tests for `terminal`.

use gpui::{AppContext, Modifiers, px};

use super::keys::key_bytes;
use super::mouse::autoscroll_lines;

fn alt() -> Modifiers {
    Modifiers {
        alt: true,
        ..Default::default()
    }
}

#[test]
fn option_composed_chars_have_no_esc_prefix() {
    // German layout: Option+7 is "|", Option+L is "@".
    assert_eq!(key_bytes("7", Some("|"), alt(), false).unwrap(), b"|");
    assert_eq!(key_bytes("l", Some("@"), alt(), false).unwrap(), b"@");
    // Plain Option+key where the OS gives the same char becomes Meta (ESC prefix).
    assert_eq!(key_bytes("b", Some("b"), alt(), false).unwrap(), b"\x1bb");
}

#[test]
fn basic_keys() {
    let none = Modifiers::default();
    assert_eq!(key_bytes("a", Some("a"), none, false).unwrap(), b"a");
    assert_eq!(key_bytes("enter", None, none, false).unwrap(), b"\r");
    assert_eq!(key_bytes("up", None, none, false).unwrap(), b"\x1b[A");
    assert_eq!(key_bytes("up", None, none, true).unwrap(), b"\x1bOA");
    let ctrl = Modifiers {
        control: true,
        ..Default::default()
    };
    assert_eq!(key_bytes("c", Some("c"), ctrl, false).unwrap(), b"\x03");
}

#[test]
fn space_bar() {
    // Windows reports the space bar with no text; macOS sends " ".
    for key_char in [None, Some(" ")] {
        assert_eq!(
            key_bytes("space", key_char, Modifiers::default(), false).unwrap(),
            b" "
        );
    }
    let ctrl = Modifiers {
        control: true,
        ..Default::default()
    };
    assert_eq!(key_bytes("space", None, ctrl, false).unwrap(), b"\0");
    assert_eq!(key_bytes("space", None, alt(), false).unwrap(), b"\x1b ");
}

#[test]
fn autoscroll_follows_the_mouse_past_the_edges() {
    let (top, height, cell) = (px(100.), px(400.), px(20.));
    assert_eq!(autoscroll_lines(px(300.), top, height, cell), 0);
    assert_eq!(autoscroll_lines(px(90.), top, height, cell), 1);
    assert_eq!(autoscroll_lines(px(510.), top, height, cell), -1);
    assert_eq!(autoscroll_lines(px(-500.), top, height, cell), 5);
    assert_eq!(autoscroll_lines(px(900.), top, height, cell), -5);
}

#[gpui::test]
fn startup_command_waits_for_the_prompt(cx: &mut gpui::TestAppContext) {
    use tokio::sync::mpsc;
    use wiz_core::session::{Shell, ShellEvent, ShellInput};

    let (input, mut sent) = mpsc::channel(16);
    let (events_tx, events) = mpsc::channel(16);
    let view = cx.new(|cx| {
        let mut v = super::TerminalView::new(Shell { input, events }, None, cx);
        v.run_on_prompt("cd /srv".into());
        v
    });
    cx.run_until_parked();
    assert!(
        sent.try_recv().is_err(),
        "typed before the shell printed anything"
    );

    events_tx
        .try_send(ShellEvent::Data(b"Last login: today\r\n".to_vec()))
        .unwrap();
    cx.run_until_parked();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(100));
    events_tx
        .try_send(ShellEvent::Data(b"root@host:~# ".to_vec()))
        .unwrap();
    cx.run_until_parked();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(250));
    cx.run_until_parked();
    assert!(
        sent.try_recv().is_err(),
        "typed while output was still coming"
    );

    cx.executor()
        .advance_clock(std::time::Duration::from_millis(100));
    cx.run_until_parked();
    let typed: Vec<u8> = std::iter::from_fn(|| sent.try_recv().ok())
        .flat_map(|m| match m {
            ShellInput::Data(d) => d,
            _ => Vec::new(),
        })
        .collect();
    assert_eq!(typed, b"cd /srv\r");
    drop(view);
}

#[test]
fn dropped_paths_are_quoted_and_joined() {
    let paths = [
        std::path::PathBuf::from("/tmp/a b.txt"),
        std::path::PathBuf::from("/tmp/c.txt"),
    ];
    let text = super::dropped_text(&paths);
    assert!(text.contains("a b.txt") && text.contains("c.txt"));
    assert!(text.contains(' '));
    assert!(super::dropped_text(&[]).is_empty());
}

#[gpui::test]
fn right_click_opens_the_menu_and_escape_closes_it(cx: &mut gpui::TestAppContext) {
    let (view, cx) = cx.add_window_view(|_, cx| super::TerminalView::restored("hello", None, cx));
    cx.run_until_parked();
    cx.simulate_mouse_down(
        gpui::point(px(40.), px(40.)),
        gpui::MouseButton::Right,
        Modifiers::default(),
    );
    assert!(view.read_with(cx, |v, _| v.menu.is_some()));
    cx.simulate_keystrokes("escape");
    assert!(view.read_with(cx, |v, _| v.menu.is_none()));
}

#[gpui::test]
fn clipboard_paste_checks_line_breaks_before_writing(cx: &mut gpui::TestAppContext) {
    use gpui::ClipboardItem;
    use tokio::sync::mpsc;
    use wiz_core::session::{Shell, ShellInput};

    let (input, mut sent) = mpsc::channel(16);
    let (_tx, events) = mpsc::channel(16);
    let (view, cx) =
        cx.add_window_view(|_, cx| super::TerminalView::new(Shell { input, events }, None, cx));
    let mut typed = || {
        std::iter::from_fn(|| sent.try_recv().ok())
            .flat_map(|m| match m {
                ShellInput::Data(d) => d,
                _ => Vec::new(),
            })
            .collect::<Vec<_>>()
    };
    cx.write_to_clipboard(ClipboardItem::new_string("one\r\ntwo\n".into()));
    view.update_in(cx, super::TerminalView::paste_clipboard);
    assert!(cx.has_pending_prompt());
    assert!(typed().is_empty());
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(typed().is_empty());
    view.update_in(cx, super::TerminalView::paste_clipboard);
    cx.write_to_clipboard(ClipboardItem::new_string("changed".into()));
    cx.simulate_prompt_answer("Paste");
    cx.run_until_parked();
    assert_eq!(typed(), b"one\rtwo\r");
    view.update_in(cx, super::TerminalView::paste_clipboard);
    assert_eq!(typed(), b"changed");
    view.update(cx, |v, _| v.term.advance(b"\x1b[?2004h"));
    cx.write_to_clipboard(ClipboardItem::new_string("one\ntwo".into()));
    view.update_in(cx, super::TerminalView::paste_clipboard);
    assert!(!cx.has_pending_prompt());
    assert_eq!(typed(), b"\x1b[200~one\rtwo\x1b[201~");
}
