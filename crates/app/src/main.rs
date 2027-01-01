//! Wiz: app startup, key bindings, menus and the main window.
// Release builds on Windows are a GUI app: no console window next to it.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod assets;
mod dialogs;
mod launch;
mod platform;
mod prefs;
mod runtime;
mod shortcuts;
#[cfg(test)]
mod testing;
mod theme;
mod update;
mod views;
mod widgets;
mod workspace;

use gpui::{App, Bounds, Menu, MenuItem, WindowBounds, WindowOptions, prelude::*, px, size};
use wiz_core::{privacy, rsync};

use views::terminal;
use workspace::{
    CloseTab, Minimize, NewHost, NextPane, NextTab, OpenSettings, PrevPane, PrevTab, QuickConnect,
    Quit, ReopenTab, ResetZoom, ShowHelp, Snippets, SplitDown, SplitLeft, SplitMenu, SplitPane,
    SplitRight, SplitUp, ToggleFullScreen, Workspace, ZoomIn, ZoomOut, ZoomWindow,
};

/// "0.1.0 (abc1234)": the workspace version plus the commit it was built from, when known.
pub fn version() -> String {
    let v = env!("CARGO_PKG_VERSION");
    match env!("WIZ_COMMIT") {
        "" => v.to_string(),
        c => format!("{v} ({c})"),
    }
}

/// Print elapsed time since start when WIZ_TIMING is set.
pub fn mark(what: &str) {
    if std::env::var_os("WIZ_TIMING").is_some()
        && let Some(t) = START.get()
    {
        eprintln!("{what}: {:?}", t.elapsed());
    }
}

/// Set at process start; read by `mark`.
static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

fn main() {
    #[cfg(unix)]
    if std::env::args_os()
        .nth(1)
        .is_some_and(|a| a == rsync::runner::BRIDGE_ARG)
    {
        rsync::runner::bridge_main();
    }
    platform::leave_terminal();
    START.get_or_init(std::time::Instant::now);
    mark("main");
    let launch = launch::parse(std::env::args_os().skip(1), std::env::current_dir().ok());
    let (folders_tx, mut folders_rx) = tokio::sync::mpsc::unbounded_channel::<Vec<String>>();
    let app = gpui_platform::application().with_assets(assets::Assets);
    let open_folders = move |urls: Vec<String>| {
        let _ = folders_tx.send(urls);
    };
    app.on_open_urls(open_folders.clone());
    app.run(|cx: &mut App| {
        mark("app run");
        mark("before fonts");
        let settings = wiz_core::config::Settings::load();
        prefs::init(settings.clone());
        let ts = cx.text_system().clone();
        // Before any lookup: the text system caches what a family resolves to.
        if let Err(e) = ts.add_fonts(
            assets::FONTS
                .iter()
                .map(|f| std::borrow::Cow::Borrowed(*f))
                .collect(),
        ) {
            eprintln!("Could not load the bundled fonts: {e}");
        }
        theme::init_fonts(&platform::font_exists(&ts), &settings);
        mark("after fonts");
        // Quit goes through Workspace, which refuses while sessions are open (if set).
        cx.on_action(|_: &Quit, cx| {
            let root = cx
                .windows()
                .into_iter()
                .find_map(|w| w.downcast::<Workspace>());
            match root {
                Some(r) if r.update(cx, Workspace::request_quit).is_ok() => {}
                _ => cx.quit(),
            }
        });
        shortcuts::apply(cx);
        cx.set_menus(vec![
            Menu {
                name: "Wiz".into(),
                items: vec![
                    MenuItem::action("Settings...", OpenSettings),
                    MenuItem::separator(),
                    MenuItem::action("Quit Wiz", Quit),
                ],
                disabled: false,
            },
            Menu {
                name: "File".into(),
                items: vec![
                    MenuItem::action("New Host", NewHost),
                    MenuItem::action("Quick Connect...", QuickConnect),
                    MenuItem::action("Snippets...", Snippets),
                    MenuItem::separator(),
                    MenuItem::action("Close Tab", CloseTab),
                    MenuItem::action("Reopen Closed Tab", ReopenTab),
                ],
                disabled: false,
            },
            Menu {
                name: "Edit".into(),
                items: vec![
                    MenuItem::action("Copy", terminal::Copy),
                    MenuItem::action("Paste", terminal::Paste),
                    MenuItem::action("Select All", terminal::SelectAll),
                    MenuItem::separator(),
                    MenuItem::action("Find...", terminal::Find),
                ],
                disabled: false,
            },
            Menu {
                name: "View".into(),
                items: vec![
                    MenuItem::action("Split Terminal", SplitPane),
                    MenuItem::action("Split Right", SplitRight),
                    MenuItem::action("Split Left", SplitLeft),
                    MenuItem::action("Split Down", SplitDown),
                    MenuItem::action("Split Up", SplitUp),
                    MenuItem::action("Split With Another Server...", SplitMenu),
                    MenuItem::separator(),
                    MenuItem::action("Zoom In", ZoomIn),
                    MenuItem::action("Zoom Out", ZoomOut),
                    MenuItem::action("Actual Size", ResetZoom),
                    MenuItem::separator(),
                    MenuItem::action("Enter Full Screen", ToggleFullScreen),
                ],
                disabled: false,
            },
            Menu {
                name: "Window".into(),
                items: vec![
                    MenuItem::action("Minimize", Minimize),
                    MenuItem::action("Zoom", ZoomWindow),
                    MenuItem::separator(),
                    MenuItem::action("Next Tab", NextTab),
                    MenuItem::action("Previous Tab", PrevTab),
                    MenuItem::action("Next Pane", NextPane),
                    MenuItem::action("Previous Pane", PrevPane),
                ],
                disabled: false,
            },
            Menu {
                name: "Help".into(),
                items: vec![MenuItem::action("Keyboard Shortcuts", ShowHelp)],
                disabled: false,
            },
        ]);
        update::start(cx);
        let mut shells: Vec<_> = launch.into_iter().map(|l| l.cwd).collect();
        while let Ok(urls) = folders_rx.try_recv() {
            shells.extend(
                urls.iter()
                    .filter_map(|u| launch::folder_from_url(u))
                    .map(Some),
            );
        }
        cx.spawn(async move |cx| {
            while let Some(urls) = folders_rx.recv().await {
                let dirs: Vec<_> = urls
                    .iter()
                    .filter_map(|u| launch::folder_from_url(u))
                    .collect();
                cx.update(|cx| {
                    let root = cx
                        .windows()
                        .into_iter()
                        .find_map(|w| w.downcast::<Workspace>());
                    let Some(root) = root else {
                        return;
                    };
                    for cwd in dirs {
                        let _ = root.update(cx, |w, window, cx| {
                            w.open_local_shell(None, Some(cwd), window, cx)
                        });
                    }
                    cx.activate(true);
                });
            }
        })
        .detach();
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(1100.), px(700.)), cx);
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..platform::window_options()
            },
            |window, cx| {
                let workspace = cx.new(|cx| {
                    let mut w = Workspace::new(window, cx);
                    if shells.is_empty() {
                        w.start_intro(window, cx);
                    }
                    for cwd in shells {
                        w.open_local_shell(None, cwd, window, cx);
                    }
                    w
                });
                platform::on_window_open(window, &workspace, cx);
                workspace
            },
        );
        cx.spawn(async move |cx| match opened.await {
            Ok(_) => mark("window opened"),
            Err(e) => {
                eprintln!("Could not open a window: {e}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        platform::on_launch(open_folders);
        cx.activate(true);
    });
}
