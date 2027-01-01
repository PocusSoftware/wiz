//! Linux: Ctrl+Shift shortcuts like Windows, a client-drawn title bar and resize borders
//! (Wayland and X11), installed editors found on `PATH`. No Keychain or rsync.

use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, App, Decorations, Div, InteractiveElement, IntoElement, Modifiers, MouseButton,
    MouseDownEvent, ResizeEdge, Stateful, StatefulInteractiveElement, Styled, TitlebarOptions,
    Window, WindowAppearance, WindowControlArea, WindowDecorations, WindowOptions, div, px,
};

pub use super::ctrl::{
    FULL_SCREEN_KEYS, MODIFIER_HINT, ZOOM_KEYS, default_shortcut, fixed_bindings, font_exists,
    format_keys, is_fixed, link_click, on_window_open, remote_shortcut, terminal_chord,
    terminal_shortcut, view_shortcut,
};

pub const PASTE_KEYS: &[&str] = &["Shift+Insert"];

/// Programs on this device (a shell, Docker, an editor, an SSH agent) can be used.
pub const LOCAL_SHELL: bool = true;

/// Wiz updates itself from the releases on GitHub.
pub const UPDATES: bool = true;

/// Wiz runs in windows on a desktop: they have window buttons, more can open, the app quits,
/// and the desktop can show through.
pub const DESKTOP: bool = true;

/// Input is touch: typing arrives from the on-screen keyboard as text, not key presses,
/// and there is no right click.
pub const TOUCH: bool = false;

pub const RSYNC: bool = false;

pub const OS: gpui::OperatingSystem = gpui::OperatingSystem::Linux;

pub const LOGO_KEY: &str = "Super+";

pub const QUIT_KEYS: &str = "Alt+F4";

pub const AGENT_DEFAULT: &str = "SSH_AUTH_SOCK";
pub const AGENT_HINT: &str = "Socket of the agent used by hosts that log in with the SSH agent. Empty uses the system agent (ssh-add).";
pub const ONEPASSWORD_AGENT: Option<&str> = Some("~/.1password/agent.sock");
pub const EDITOR_HINT: &str = "Program that opens files with Enter. Pick one below, browse, or type a program name or path. Empty uses the first installed one below.";

/// Ctrl+V is the shell's literal-next, so only Shift+Insert pastes outside the chord.
pub fn terminal_paste(m: Modifiers, key: &str) -> bool {
    key == "insert" && m.shift && !m.control && !m.alt
}

/// AltGr is its own level in xkb and arrives without Ctrl or Alt, so it needs no exception.
/// A dropped file's path as the shell reads it: single-quoted.
pub fn quote_path(path: &str) -> String {
    wiz_core::process::shell_quote(path)
}

pub fn types_char(m: Modifiers) -> bool {
    !m.platform && !m.control
}

pub fn alt_gr(_: Modifiers, _: &str, _: Option<&str>) -> bool {
    false
}

pub fn on_launch(_: impl Fn(Vec<String>) + 'static) {}

pub fn leave_terminal() {
    use std::io::IsTerminal;
    use std::os::unix::process::CommandExt;
    if cfg!(debug_assertions) || !std::io::stdin().is_terminal() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let child = wiz_core::process::command(exe)
        .args(std::env::args_os().skip(1))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .process_group(0)
        .spawn();
    if child.is_ok() {
        std::process::exit(0);
    }
}

/// The app draws its own title bar, so it asks for client-side decorations. `app_id`
/// matches the `.desktop` file, which gives the window its icon.
pub fn window_options() -> WindowOptions {
    WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some("Wiz".into()),
            appears_transparent: true,
            traffic_light_position: None,
        }),
        app_id: Some(wiz_core::APP_ID.into()),
        window_decorations: Some(WindowDecorations::Client),
        ..Default::default()
    }
}

pub fn blur_available() -> bool {
    true
}

/// Width of the invisible borders that resize a client-decorated window.
const EDGE: f32 = 5.;

/// Borders along the window's edges that start a compositor resize. None when the window
/// is server-decorated, or tiled or maximized (nothing to drag then).
pub fn resize_handles(window: &Window) -> Vec<AnyElement> {
    let Decorations::Client { tiling } = window.window_decorations() else {
        return Vec::new();
    };
    if tiling.is_tiled() {
        return Vec::new();
    }
    use ResizeEdge::*;
    [
        Top,
        Bottom,
        Left,
        Right,
        TopLeft,
        TopRight,
        BottomLeft,
        BottomRight,
    ]
    .into_iter()
    .map(resize_handle)
    .collect()
}

fn resize_handle(edge: ResizeEdge) -> AnyElement {
    use ResizeEdge::*;
    let d = div().absolute().occlude();
    let corner = px(EDGE * 2.);
    let d = match edge {
        Top => d.top_0().left_0().w_full().h(px(EDGE)),
        Bottom => d.bottom_0().left_0().w_full().h(px(EDGE)),
        Left => d.top_0().left_0().h_full().w(px(EDGE)),
        Right => d.top_0().right_0().h_full().w(px(EDGE)),
        TopLeft => d.top_0().left_0().size(corner),
        TopRight => d.top_0().right_0().size(corner),
        BottomLeft => d.bottom_0().left_0().size(corner),
        BottomRight => d.bottom_0().right_0().size(corner),
    };
    let d = match edge {
        Top | Bottom => d.cursor_ns_resize(),
        Left | Right => d.cursor_ew_resize(),
        TopLeft | BottomRight => d.cursor_nwse_resize(),
        TopRight | BottomLeft => d.cursor_nesw_resize(),
    };
    d.on_mouse_down(MouseButton::Left, move |_, window, cx| {
        cx.stop_propagation();
        window.start_window_resize(edge);
    })
    .into_any_element()
}

/// Drag moves the window, double-click maximizes or restores it.
pub fn title_bar<E: InteractiveElement>(el: E) -> E {
    el.on_mouse_down(MouseButton::Left, |ev: &MouseDownEvent, window, _| {
        if ev.click_count >= 2 {
            window.zoom_window();
        } else {
            window.start_window_move();
        }
    })
}

pub fn window_button(
    el: Stateful<Div>,
    _: WindowControlArea,
    action: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    el.on_click(move |_, w, cx| action(w, cx))
}

/// Editors offered as quick picks when installed, with the programs they install (Arch
/// names Zed's `zeditor`).
const KNOWN_EDITORS: &[(&str, &[&str])] = &[
    ("Visual Studio Code", &["code"]),
    ("Cursor", &["cursor"]),
    ("Zed", &["zeditor", "zed"]),
    ("Sublime Text", &["subl"]),
    ("Kate", &["kate"]),
    ("GNOME Text Editor", &["gnome-text-editor"]),
    ("gedit", &["gedit"]),
    ("Mousepad", &["mousepad"]),
    ("Windsurf", &["windsurf"]),
    ("VSCodium", &["codium"]),
];

fn on_path(program: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(program))
        .find(|p| p.is_file())
}

fn editor_program(name: &str) -> Option<PathBuf> {
    let (_, programs) = KNOWN_EDITORS.iter().find(|(n, _)| *n == name)?;
    programs.iter().find_map(|p| on_path(p))
}

pub fn installed_editors() -> Vec<&'static str> {
    KNOWN_EDITORS
        .iter()
        .map(|(n, _)| *n)
        .filter(|n| editor_program(n).is_some())
        .collect()
}

/// Open a local file in `app` (a known editor's name or a program), or in the first
/// installed known editor. Never `xdg-open`: a server file named like a `.desktop` file or
/// script could run.
pub fn open_in_editor(path: &Path, app: &str) -> std::io::Result<()> {
    let program = match app {
        "" => installed_editors()
            .first()
            .and_then(|n| editor_program(n))
            .ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "No text editor found. Pick one under Settings.",
                )
            })?,
        _ => editor_program(app).unwrap_or_else(|| PathBuf::from(app)),
    };
    std::process::Command::new(program)
        .arg(path)
        .spawn()
        .map(drop)
}

pub fn local_user() -> Option<String> {
    std::env::var("USER").ok()
}

/// Whether the desktop prefers dark colors. gpui has no high contrast setting on Linux.
pub fn system_look(window: &Window) -> (bool, bool) {
    let dark = matches!(
        window.appearance(),
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    );
    (dark, false)
}

fn folder_menu_files() -> Option<[PathBuf; 2]> {
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| Some(std::env::home_dir()?.join(".local/share")))?;
    Some([
        data.join("kio/servicemenus/software.pocus.wiz.desktop"),
        data.join("nautilus/scripts/Open in Wiz"),
    ])
}

fn desktop_arg(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '`' | '$' => out.push_str("\\\\"),
            '\\' => out.push_str("\\\\\\"),
            '%' => out.push('%'),
            _ => {}
        }
        out.push(c);
    }
    out.push('"');
    out
}

pub fn folder_menu() -> Option<bool> {
    Some(folder_menu_files()?.iter().any(|f| f.exists()))
}

pub fn set_folder_menu(on: bool) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let files = folder_menu_files().ok_or_else(|| std::io::Error::other("No home folder"))?;
    if !on {
        for f in files {
            match std::fs::remove_file(f) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        return Ok(());
    }
    let exe = std::env::current_exe()?.to_string_lossy().into_owned();
    let dolphin = format!(
        "[Desktop Entry]\nType=Service\nMimeType=inode/directory;\nActions=open;\n\
         X-KDE-Priority=TopLevel\n\n[Desktop Action open]\nName=Open in Wiz\n\
         Icon=software.pocus.wiz\nExec={} --cwd %f\n",
        desktop_arg(&exe)
    );
    let nautilus = format!(
        "#!/bin/sh\nexec {} --cwd \"${{1:-$PWD}}\"\n",
        wiz_core::process::shell_quote(&exe)
    );
    for (file, text) in files.iter().zip([dolphin, nautilus]) {
        let dir = file.parent().expect("menu files sit in a folder");
        std::fs::create_dir_all(dir)?;
        let tmp = dir.join(".wiz-folder-menu.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?;
        std::fs::rename(&tmp, file)?;
    }
    Ok(())
}

pub fn cli_command() -> Option<bool> {
    None
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "same signature as on macOS, where installing the command can fail"
)]
pub fn set_cli_command(_: bool) -> std::io::Result<()> {
    Ok(())
}

pub fn update_target() -> Option<PathBuf> {
    if cfg!(debug_assertions) {
        None
    } else {
        std::env::current_exe().ok()
    }
}

pub fn unpack_update(file: &Path, dir: &Path) -> std::io::Result<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let ok = wiz_core::process::command("tar")
        .arg("-xzf")
        .arg(file)
        .arg("-C")
        .arg(dir)
        .arg("wiz/wiz")
        .status()?
        .success();
    let bin = dir.join("wiz/wiz");
    if !ok || !bin.is_file() {
        return Err(std::io::Error::other("the update has no wiz binary inside"));
    }
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755))?;
    Ok(bin)
}

pub fn relaunch(target: &Path) -> std::io::Result<()> {
    wiz_core::process::command("/bin/sh")
        .args([
            "-c",
            r#"while kill -0 "$1" 2>/dev/null; do sleep 0.2; done; "$2" >/dev/null 2>&1 &"#,
            "sh",
        ])
        .arg(std::process::id().to_string())
        .arg(target)
        .spawn()
        .map(drop)
}

#[cfg(test)]
mod tests {
    //! Tests for `platform::linux`.

    use gpui::Modifiers;

    use super::{alt_gr, desktop_arg, folder_menu, set_folder_menu, terminal_paste, types_char};

    fn mods(control: bool, shift: bool, alt: bool) -> Modifiers {
        Modifiers {
            control,
            shift,
            alt,
            ..Default::default()
        }
    }

    #[test]
    fn paste_keys() {
        assert!(terminal_paste(mods(false, true, false), "insert"));
        assert!(!terminal_paste(mods(true, false, false), "v"));
        assert!(!terminal_paste(Modifiers::default(), "insert"));
    }

    #[test]
    fn ctrl_alt_is_a_shortcut() {
        assert!(types_char(mods(false, true, true)));
        assert!(!types_char(mods(true, false, true)));
        assert!(!alt_gr(mods(true, false, true), "q", Some("@")));
    }

    #[test]
    fn desktop_exec_arguments_are_escaped_twice() {
        assert_eq!(desktop_arg("/opt/wiz"), "\"/opt/wiz\"");
        assert_eq!(
            desktop_arg(r#"/a "b"/$c\d%"#),
            r#""/a \\"b\\"/\\$c\\\\d%%""#
        );
    }

    #[test]
    fn folder_menu_files_are_written_and_removed() {
        use std::os::unix::fs::PermissionsExt;
        let _g = crate::testing::GLOBALS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let dir = tempfile::tempdir().unwrap();
        // SAFETY: tests that change the environment hold `GLOBALS`.
        unsafe { std::env::set_var("XDG_DATA_HOME", dir.path()) };
        assert_eq!(folder_menu(), Some(false));
        set_folder_menu(true).unwrap();
        assert_eq!(folder_menu(), Some(true));
        let script = dir.path().join("nautilus/scripts/Open in Wiz");
        let mode = std::fs::metadata(&script).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755);
        let service = dir
            .path()
            .join("kio/servicemenus/software.pocus.wiz.desktop");
        assert!(
            std::fs::read_to_string(service)
                .unwrap()
                .contains("--cwd %f")
        );
        set_folder_menu(false).unwrap();
        assert_eq!(folder_menu(), Some(false));
        set_folder_menu(false).unwrap();
        // SAFETY: as above.
        unsafe { std::env::remove_var("XDG_DATA_HOME") };
    }
}
