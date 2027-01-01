//! Tests for `sftp`.

use gpui::{Modifiers, TestAppContext, point, px, size};

use super::file_ops::FsOp;
use super::transfers::{group_by_folder, self_copy_error};
use super::*;

fn n(v: &[&str]) -> Vec<String> {
    v.iter().map(ToString::to_string).collect()
}

#[test]
fn refuses_same_folder_and_self_nesting() {
    assert!(self_copy_error(true, "/a/b", "/a/b", &n(&["f"])).is_some());
    assert!(self_copy_error(true, "/a/b/", "/a/b", &n(&["f"])).is_some());
    assert!(self_copy_error(true, "/a", "/a/dir", &n(&["dir"])).is_some());
    assert!(self_copy_error(true, "/a", "/a/dir/deeper", &n(&["dir"])).is_some());
}

#[test]
fn allows_normal_copies() {
    assert!(self_copy_error(true, "/a", "/b", &n(&["x"])).is_none());
    // Prefix of the name but a different folder.
    assert!(self_copy_error(true, "/a", "/a/dirty", &n(&["dir"])).is_none());
    // Different file systems can use identical paths.
    assert!(self_copy_error(false, "/a", "/a", &n(&["x"])).is_none());
}

#[cfg(windows)]
#[test]
fn refuses_self_nesting_with_windows_paths() {
    assert!(self_copy_error(true, r"C:\a", r"C:\a", &n(&["f"])).is_some());
    assert!(self_copy_error(true, r"C:\a", r"C:\a\dir", &n(&["dir"])).is_some());
    assert!(self_copy_error(true, r"C:\a", r"C:\b", &n(&["dir"])).is_none());
}

#[gpui::test]
fn keys_and_clicks_reach_the_right_pane(cx: &mut TestAppContext) {
    let (view, cx) =
        cx.add_window_view(|_, cx| SftpView::new(Source::Local, Source::Local, vec![], cx));
    cx.simulate_resize(size(px(1000.), px(600.)));
    let pane = |cx: &mut gpui::VisualTestContext, side: Side| {
        view.read_with(cx, |v, _| v.pane(side).focus.clone())
    };
    let (left, right) = (pane(cx, Side::Left), pane(cx, Side::Right));
    cx.update(|w, cx| w.focus(&left, cx));
    cx.run_until_parked();
    // The arrows switch panes.
    cx.simulate_keystrokes("right");
    assert!(cx.update(|w, _| right.is_focused(w)));
    cx.simulate_keystrokes("left");
    assert!(cx.update(|w, _| left.is_focused(w)));
    // From a button in the pane, the keys are not for the file list.
    cx.update(Window::focus_next);
    let on_button = |cx: &mut gpui::VisualTestContext| {
        cx.update(|w, cx| !left.is_focused(w) && left.contains_focused(w, cx))
    };
    assert!(on_button(cx));
    cx.simulate_keystrokes("right delete");
    assert!(on_button(cx));
    assert!(view.read_with(cx, |v, _| v.prompts.is_empty()));
    // A click on a button in the other pane makes that pane the one keys go to.
    cx.update(|w, cx| w.focus(&right, cx));
    cx.simulate_click(point(px(20.), px(11.)), Modifiers::default());
    assert!(cx.update(|w, _| left.is_focused(w)));
}

#[gpui::test]
fn a_narrow_window_shows_one_pane_and_switches_to_the_other(cx: &mut TestAppContext) {
    let (view, cx) =
        cx.add_window_view(|_, cx| SftpView::new(Source::Local, Source::Local, vec![], cx));
    cx.simulate_resize(size(px(390.), px(700.)));
    cx.run_until_parked();
    assert!(view.read_with(cx, |v, _| v.compact && v.active == Side::Right));
    let swap = cx
        .debug_bounds("sftp-swap")
        .expect("no button to switch panes");
    cx.simulate_click(swap.center(), Modifiers::default());
    assert!(view.read_with(cx, |v, _| v.active == Side::Left));
}

#[gpui::test]
fn the_line_between_the_panes_can_be_dragged(cx: &mut TestAppContext) {
    let (view, cx) =
        cx.add_window_view(|_, cx| SftpView::new(Source::Local, Source::Local, vec![], cx));
    cx.simulate_resize(size(px(1000.), px(600.)));
    cx.run_until_parked();
    let none = Modifiers::default();
    let at = |x: f32| point(px(x), px(300.));
    cx.simulate_mouse_down(at(500.), MouseButton::Left, none);
    for x in [480., 400., 300.] {
        cx.simulate_mouse_move(at(x), MouseButton::Left, none);
    }
    cx.simulate_mouse_up(at(300.), MouseButton::Left, none);
    let split = view.read_with(cx, |v, _| v.split);
    assert!((split - 0.3).abs() < 0.02, "{split}");
    cx.simulate_mouse_down(at(300.), MouseButton::Left, none);
    for x in [280., 100., 0.] {
        cx.simulate_mouse_move(at(x), MouseButton::Left, none);
    }
    cx.simulate_mouse_up(at(0.), MouseButton::Left, none);
    assert_eq!(view.read_with(cx, |v, _| v.split), MIN_SPLIT);
    cx.simulate_click(at(200.), none);
    cx.simulate_event(MouseDownEvent {
        position: at(200.),
        button: MouseButton::Left,
        modifiers: none,
        click_count: 2,
        first_mouse: false,
    });
    cx.simulate_event(gpui::MouseUpEvent {
        position: at(200.),
        button: MouseButton::Left,
        modifiers: none,
        click_count: 2,
    });
    assert_eq!(view.read_with(cx, |v, _| v.split), 0.5);
}

fn folder_with(names: &[&str]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for n in names {
        std::fs::write(dir.path().join(n), "x").unwrap();
    }
    dir
}

fn context(v: &SftpView, _: &gpui::App) -> Option<(Side, bool)> {
    match v.menu {
        Some(Menu::Context { side, on_file, .. }) => Some((side, on_file)),
        _ => None,
    }
}

#[gpui::test]
fn right_click_opens_a_menu_for_files_or_the_folder(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let dir = folder_with(&["alpha", "beta", "gamma"]);
    let (view, cx) =
        cx.add_window_view(|_, cx| SftpView::new(Source::Local, Source::Local, vec![], cx));
    cx.simulate_resize(size(px(1000.), px(600.)));
    let path = dir.path().to_string_lossy().into_owned();
    view.update(cx, |v, cx| v.go(Side::Left, path, Nav::New, cx));
    settle(cx, &view);
    let none = Modifiers::default();
    let right_click = |cx: &mut gpui::VisualTestContext, y: f32| {
        cx.simulate_mouse_down(point(px(200.), px(y)), MouseButton::Right, none);
        cx.simulate_mouse_up(point(px(200.), px(y)), MouseButton::Right, none);
    };

    right_click(cx, 560.);
    assert_eq!(view.read_with(cx, context), Some((Side::Left, false)));

    let row = (40..300)
        .step_by(4)
        .map(|y| y as f32)
        .find(|&y| {
            right_click(cx, y);
            view.read_with(cx, context) == Some((Side::Left, true))
        })
        .expect("a row takes the right click");
    view.read_with(cx, |v, _| assert_eq!(v.left.selected_names(), ["alpha"]));

    view.update(cx, |v, _| {
        v.left.selected = ["alpha", "beta"].map(String::from).into_iter().collect();
    });
    right_click(cx, row);
    view.read_with(cx, |v, _| {
        assert_eq!(v.left.selected_names(), ["alpha", "beta"]);
    });

    cx.simulate_keystrokes("escape");
    assert!(view.read_with(cx, |v, _| v.menu.is_none()));
}

#[gpui::test]
fn the_filter_narrows_the_folder_and_drops_hidden_selections(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let dir = folder_with(&["alpha", "beta", "gamma"]);
    let inner = dir.path().join("inner");
    std::fs::create_dir(&inner).unwrap();
    let (view, cx) =
        cx.add_window_view(|_, cx| SftpView::new(Source::Local, Source::Local, vec![], cx));
    cx.simulate_resize(size(px(1000.), px(600.)));
    let path = dir.path().to_string_lossy().into_owned();
    view.update(cx, |v, cx| v.go(Side::Left, path, Nav::New, cx));
    settle(cx, &view);
    view.update(cx, |v, _| v.left.selected = ["beta".to_string()].into());
    view.update_in(cx, |v, w, cx| v.open_filter(Side::Left, w, cx));
    cx.simulate_input("AL");
    view.read_with(cx, |v, _| {
        let names: Vec<_> = v.left.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["alpha"]);
        assert!(v.left.selected_names().is_empty());
    });
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| {
        assert!(v.left.filter.is_none());
        assert_eq!(v.left.entries.len(), 4);
    });
    view.update_in(cx, |v, w, cx| v.open_filter(Side::Left, w, cx));
    cx.simulate_input("zzz");
    assert!(view.read_with(cx, |v, _| v.left.entries.is_empty()));
    let inner = inner.to_string_lossy().into_owned();
    view.update(cx, |v, cx| v.go(Side::Left, inner, Nav::New, cx));
    settle(cx, &view);
    view.read_with(cx, |v, _| {
        assert!(v.left.filter.is_none() && v.left.query.is_empty());
    });
}

fn settle_search(cx: &mut gpui::VisualTestContext, view: &Entity<SftpView>) {
    for _ in 0..500 {
        cx.run_until_parked();
        if view.read_with(cx, |v, _| !v.left.loading && !v.left.searching) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("search never finished");
}

#[gpui::test]
fn the_search_button_opens_and_closes_the_search_bar(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let dir = folder_with(&["alpha"]);
    let (view, cx) =
        cx.add_window_view(|_, cx| SftpView::new(Source::Local, Source::Local, vec![], cx));
    let path = dir.path().to_string_lossy().into_owned();
    view.update(cx, |v, cx| v.go(Side::Left, path, Nav::New, cx));
    settle(cx, &view);
    view.update_in(cx, |v, w, cx| v.toggle_filter(Side::Left, w, cx));
    assert!(view.read_with(cx, |v, _| v.left.filter.is_some()));
    cx.simulate_input("alp");
    view.update_in(cx, |v, w, cx| v.toggle_filter(Side::Left, w, cx));
    view.read_with(cx, |v, _| {
        assert!(v.left.filter.is_none() && v.left.query.is_empty());
    });
}

#[gpui::test]
fn the_filter_searches_subfolders(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let dir = folder_with(&["alpha", "beta"]);
    let sub = dir.path().join("sub");
    std::fs::create_dir(&sub).unwrap();
    for f in ["alpha-2", ".alpha-hidden", "gamma"] {
        std::fs::write(sub.join(f), "x").unwrap();
    }
    let (view, cx) =
        cx.add_window_view(|_, cx| SftpView::new(Source::Local, Source::Local, vec![], cx));
    cx.simulate_resize(size(px(1000.), px(600.)));
    let path = dir.path().to_string_lossy().into_owned();
    view.update(cx, |v, cx| {
        v.left.hidden = false;
        v.go(Side::Left, path, Nav::New, cx)
    });
    settle(cx, &view);
    view.update_in(cx, |v, w, cx| v.open_filter(Side::Left, w, cx));
    cx.simulate_input("alpha");
    view.update(cx, |v, cx| {
        v.left.deep = true;
        v.search(Side::Left, false, cx);
    });
    settle_search(cx, &view);
    let shown = |cx: &mut gpui::VisualTestContext| {
        view.read_with(cx, |v, _| {
            v.left
                .entries
                .iter()
                .map(|e| e.name.clone())
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(shown(cx), ["alpha", "sub/alpha-2"]);

    std::fs::remove_file(sub.join("alpha-2")).unwrap();
    view.update(cx, |v, cx| v.refresh(Side::Left, cx));
    settle_search(cx, &view);
    assert_eq!(shown(cx), ["alpha"]);

    let sub = sub.to_string_lossy().into_owned();
    view.update(cx, |v, cx| v.go(Side::Left, sub, Nav::New, cx));
    settle(cx, &view);
    view.read_with(cx, |v, _| {
        assert!(v.left.found.is_none() && !v.left.deep && v.left.query.is_empty());
    });
}

fn press(cx: &mut gpui::VisualTestContext, key: &'static str) {
    cx.simulate_keystrokes(key);
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse(key).unwrap(),
    });
}

#[gpui::test]
fn delete_asks_with_the_button_focused(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let dir = folder_with(&["keep", "gone"]);
    let (view, cx) =
        cx.add_window_view(|_, cx| SftpView::new(Source::Local, Source::Local, vec![], cx));
    cx.simulate_resize(size(px(1000.), px(600.)));
    let path = dir.path().to_string_lossy().into_owned();
    view.update(cx, |v, cx| v.go(Side::Left, path, Nav::New, cx));
    settle(cx, &view);
    let (pane, confirm) =
        view.read_with(cx, |v, _| (v.left.focus.clone(), v.confirm_focus.clone()));
    let ask = |cx: &mut gpui::VisualTestContext, name: &str| {
        view.update(cx, |v, _| v.left.selected = [name.to_string()].into());
        cx.update(|w, cx| w.focus(&pane, cx));
        cx.simulate_keystrokes("delete");
        cx.run_until_parked();
    };

    ask(cx, "keep");
    assert!(cx.update(|w, _| confirm.is_focused(w)));
    cx.simulate_keystrokes("tab");
    press(cx, "enter");
    assert!(view.read_with(cx, |v, _| v.prompts.is_empty()));
    assert!(dir.path().join("keep").exists());

    ask(cx, "gone");
    press(cx, "enter");
    for _ in 0..100 {
        cx.run_until_parked();
        if !dir.path().join("gone").exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!dir.path().join("gone").exists());
    assert!(cx.update(|w, _| pane.is_focused(w)));
}

#[gpui::test]
fn changing_folders_dismisses_a_pending_delete(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let src = folder_with(&["same"]);
    let dst = folder_with(&["same"]);
    let (view, cx) =
        cx.add_window_view(|_, cx| SftpView::new(Source::Local, Source::Local, vec![], cx));
    view.update(cx, |v, cx| {
        v.go(
            Side::Right,
            src.path().to_string_lossy().into_owned(),
            Nav::New,
            cx,
        )
    });
    settle(cx, &view);
    view.update_in(cx, |v, w, cx| {
        v.right.selected.insert("same".into());
        v.ask_delete(Side::Right, w, cx);
        assert!(matches!(v.prompts.front(), Some(Prompt::Delete(..))));
        v.go(
            Side::Right,
            dst.path().to_string_lossy().into_owned(),
            Nav::New,
            cx,
        );
    });
    settle(cx, &view);
    assert!(view.read_with(cx, |v, _| v.prompts.is_empty()));
}

#[gpui::test]
fn archives_and_other_binaries_do_not_open_in_the_editor(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let dir = folder_with(&["backup.zip", "logs.TAR.GZ"]);
    let (view, cx) =
        cx.add_window_view(|_, cx| SftpView::new(Source::Local, Source::Local, vec![], cx));
    let path = dir.path().to_string_lossy().into_owned();
    view.update(cx, |v, cx| v.go(Side::Left, path, Nav::New, cx));
    settle(cx, &view);
    for ix in 0..2 {
        view.update(cx, |v, cx| {
            v.left.error = None;
            v.open_dir(Side::Left, ix, cx);
        });
        view.read_with(cx, |v, _| {
            let err = v.left.error.as_deref().unwrap_or_default();
            assert!(err.contains("not a text file"), "{err}");
            assert!(v.edits.is_empty());
        });
    }
}

#[gpui::test]
fn a_failed_operation_keeps_its_error_after_the_reload(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let dir = folder_with(&["dup"]);
    let (view, cx) =
        cx.add_window_view(|_, cx| SftpView::new(Source::Local, Source::Local, vec![], cx));
    let path = dir.path().to_string_lossy().into_owned();
    view.update(cx, |v, cx| v.go(Side::Left, path, Nav::New, cx));
    settle(cx, &view);
    view.update(cx, |v, cx| {
        v.fs_op(Side::Left, FsOp::Mkdir("dup".into()), cx)
    });
    for _ in 0..500 {
        cx.run_until_parked();
        if view.read_with(cx, |v, _| v.left.error.is_some()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    settle(cx, &view);
    assert!(view.read_with(cx, |v, _| v.left.error.is_some()));
}

#[gpui::test]
fn an_idle_tab_stops_ticking(cx: &mut TestAppContext) {
    let (view, cx) =
        cx.add_window_view(|_, cx| SftpView::new(Source::Local, Source::Local, vec![], cx));
    assert!(!view.read_with(cx, |v, _| v.ticking));
    view.update(cx, SftpView::tick_while_busy);
    assert!(view.read_with(cx, |v, _| v.ticking));
    cx.executor().advance_clock(Duration::from_millis(600));
    cx.run_until_parked();
    assert!(!view.read_with(cx, |v, _| v.ticking));
}

#[gpui::test]
fn mouse_buttons_go_back_and_forward_in_history(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let inner = dir.path().join("inner");
    std::fs::create_dir(&inner).unwrap();
    let (view, cx) =
        cx.add_window_view(|_, cx| SftpView::new(Source::Local, Source::Local, vec![], cx));
    cx.simulate_resize(size(px(1000.), px(600.)));
    let open = |cx: &mut gpui::VisualTestContext, path: &std::path::Path| {
        let path = path.to_string_lossy().into_owned();
        view.update(cx, |v, cx| v.go(Side::Left, path, Nav::New, cx));
        settle(cx, &view);
    };
    settle(cx, &view);
    open(cx, dir.path());
    open(cx, &inner);
    let start = view.read_with(cx, |v, _| v.left.history.last().cloned());
    cx.simulate_mouse_down(
        point(px(200.), px(300.)),
        MouseButton::Navigate(NavigationDirection::Back),
        Modifiers::default(),
    );
    settle(cx, &view);
    view.read_with(cx, |v, _| assert_eq!(Some(v.left.path.clone()), start));
    cx.simulate_mouse_down(
        point(px(200.), px(300.)),
        MouseButton::Navigate(NavigationDirection::Forward),
        Modifiers::default(),
    );
    settle(cx, &view);
    let inner = std::fs::canonicalize(&inner).unwrap();
    view.read_with(cx, |v, _| {
        assert_eq!(v.left.path, inner.to_string_lossy());
        assert!(v.left.forward.is_empty());
    });
    cx.simulate_mouse_down(
        point(px(200.), px(300.)),
        MouseButton::Navigate(NavigationDirection::Back),
        Modifiers::default(),
    );
    settle(cx, &view);
    view.read_with(cx, |v, _| assert_eq!(v.left.forward.len(), 1));
    open(cx, &inner);
    view.read_with(cx, |v, _| assert!(v.left.forward.is_empty()));
}

#[test]
fn dropped_paths_are_grouped_by_folder() {
    let p = |s: &str| PathBuf::from(s);
    let groups = group_by_folder(&[p("/a/x"), p("/b/y"), p("/a/z"), p("/")]);
    assert_eq!(
        groups,
        [
            ("/a".to_string(), n(&["x", "z"])),
            ("/b".to_string(), n(&["y"]))
        ]
    );
}

#[gpui::test]
fn queued_overwrites_use_the_folder_checked_before_navigation(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let src = folder_with(&["one"]);
    let second = folder_with(&["two"]);
    let dst = folder_with(&["one", "two"]);
    let other = folder_with(&["one", "two"]);
    std::fs::write(src.path().join("one"), "new").unwrap();
    std::fs::write(second.path().join("two"), "new").unwrap();
    let (view, cx) =
        cx.add_window_view(|_, cx| SftpView::new(Source::Local, Source::Local, vec![], cx));
    cx.simulate_resize(size(px(1000.), px(600.)));
    view.update(cx, |v, cx| {
        v.right.path = dst.path().to_string_lossy().into_owned();
        v.drop_paths(
            Side::Right,
            &[src.path().join("one"), second.path().join("two")],
            cx,
        );
    });
    for _ in 0..100 {
        cx.run_until_parked();
        if view.read_with(cx, |v, _| v.prompts.len() == 2) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    view.update(cx, |v, cx| {
        v.go(
            Side::Right,
            other.path().to_string_lossy().into_owned(),
            Nav::New,
            cx,
        );
    });
    settle(cx, &view);
    for _ in 0..2 {
        let overwrite = cx.debug_bounds("p-over").unwrap();
        cx.simulate_click(overwrite.center(), Modifiers::default());
        cx.run_until_parked();
    }
    for _ in 0..100 {
        cx.run_until_parked();
        if view.read_with(cx, |v, _| {
            v.transfers
                .iter()
                .filter(|t| matches!(t.state, TState::Done))
                .count()
                == 2
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    for name in ["one", "two"] {
        assert_eq!(std::fs::read(other.path().join(name)).unwrap(), b"x");
        assert_eq!(std::fs::read(dst.path().join(name)).unwrap(), b"new");
    }
}

#[gpui::test]
fn copy_and_paste_files_remembers_the_source_folder(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let src = folder_with(&["one.txt", "two.txt"]);
    let dst = tempfile::tempdir().unwrap();
    let (view, cx) =
        cx.add_window_view(|_, cx| SftpView::new(Source::Local, Source::Local, vec![], cx));
    cx.simulate_resize(size(px(1000.), px(600.)));
    let src_path = src.path().to_string_lossy().into_owned();
    let dst_path = dst.path().to_string_lossy().into_owned();
    view.update(cx, |v, cx| v.go(Side::Left, src_path, Nav::New, cx));
    settle(cx, &view);
    let focus = view.read_with(cx, |v, _| v.left.focus.clone());
    view.update(cx, |v, _| {
        v.left.selected = ["one.txt".into(), "two.txt".into()].into()
    });
    cx.update(|w, cx| w.focus(&focus, cx));
    let is_mac = cx.update(|_, cx| cx.platform_info().is_mac());
    press(cx, if is_mac { "cmd-c" } else { "ctrl-c" });
    view.update(cx, |v, cx| v.go(Side::Left, dst_path, Nav::New, cx));
    settle(cx, &view);
    press(cx, if is_mac { "cmd-v" } else { "ctrl-v" });
    for _ in 0..500 {
        cx.run_until_parked();
        if dst.path().join("one.txt").exists() && dst.path().join("two.txt").exists() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("clipboard files were not copied");
}

#[gpui::test]
fn paste_copies_files_from_the_system_clipboard(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let src = folder_with(&["one.txt"]);
    let dst = tempfile::tempdir().unwrap();
    let (view, cx) =
        cx.add_window_view(|_, cx| SftpView::new(Source::Local, Source::Local, vec![], cx));
    cx.simulate_resize(size(px(1000.), px(600.)));
    let dst_path = dst.path().to_string_lossy().into_owned();
    view.update(cx, |v, cx| v.go(Side::Right, dst_path, Nav::New, cx));
    settle(cx, &view);
    let focus = view.read_with(cx, |v, _| v.right.focus.clone());
    cx.update(|w, cx| w.focus(&focus, cx));
    cx.write_to_clipboard(gpui::ClipboardItem {
        entries: vec![gpui::ClipboardEntry::ExternalPaths(ExternalPaths(
            [src.path().join("one.txt")].into_iter().collect(),
        ))],
    });
    let is_mac = cx.update(|_, cx| cx.platform_info().is_mac());
    press(cx, if is_mac { "cmd-v" } else { "ctrl-v" });
    for _ in 0..500 {
        cx.run_until_parked();
        if dst.path().join("one.txt").exists() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("system clipboard file was not copied");
}

#[gpui::test]
fn files_dropped_from_another_app_are_copied_into_the_pane(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let src = tempfile::tempdir().unwrap();
    let dst = tempfile::tempdir().unwrap();
    std::fs::write(src.path().join("one.txt"), "1").unwrap();
    std::fs::create_dir(src.path().join("dir")).unwrap();
    std::fs::write(src.path().join("dir/two.txt"), "2").unwrap();
    let (view, cx) =
        cx.add_window_view(|_, cx| SftpView::new(Source::Local, Source::Local, vec![], cx));
    cx.simulate_resize(size(px(1000.), px(600.)));
    settle(cx, &view);
    let dst_path = dst.path().to_string_lossy().into_owned();
    view.update(cx, |v, cx| v.go(Side::Right, dst_path, Nav::New, cx));
    settle(cx, &view);

    let at = point(px(750.), px(300.));
    let paths = ExternalPaths(
        [src.path().join("one.txt"), src.path().join("dir")]
            .into_iter()
            .collect(),
    );
    cx.simulate_event(gpui::FileDropEvent::Entered {
        position: at,
        paths,
    });
    cx.simulate_event(gpui::FileDropEvent::Submit { position: at });

    let copied = dst.path().join("dir/two.txt");
    for _ in 0..500 {
        cx.run_until_parked();
        if copied.exists() && dst.path().join("one.txt").exists() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("dropped files were not copied");
}

fn settle(cx: &mut gpui::VisualTestContext, view: &Entity<SftpView>) {
    for _ in 0..500 {
        cx.run_until_parked();
        if view.read_with(cx, |v, _| !v.left.loading && !v.right.loading) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("listing never finished");
}
