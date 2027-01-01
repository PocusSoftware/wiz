//! Windows: Ctrl+Shift shortcuts (plain Ctrl belongs to the shell, except paste and tab
//! switching), native title bar areas, installed editors, Notepad or a named program for
//! files. No Keychain or rsync.

use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, App, Div, InteractiveElement, Modifiers, MouseButton, MouseDownEvent, Stateful,
    StatefulInteractiveElement, TitlebarOptions, Window, WindowAppearance, WindowControlArea,
    WindowOptions,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, HTCAPTION, IsZoomed, PostMessageW, SC_MOVE, SPI_GETHIGHCONTRAST, SW_MAXIMIZE,
    SW_RESTORE, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, ShowWindowAsync, SystemParametersInfoW,
    WM_SYSCOMMAND,
};

pub use super::ctrl::{
    FULL_SCREEN_KEYS, MODIFIER_HINT, ZOOM_KEYS, default_shortcut, fixed_bindings, font_exists,
    format_keys, is_fixed, link_click, on_window_open, remote_shortcut, terminal_chord,
    terminal_shortcut, view_shortcut,
};

pub const PASTE_KEYS: &[&str] = &["Ctrl+V", "Shift+Insert"];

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

/// rsync transfers need the macOS bridge; Windows uses SFTP only.
pub const RSYNC: bool = false;

/// How gpui spells keystrokes here.
pub const OS: gpui::OperatingSystem = gpui::OperatingSystem::Windows;

/// How `format_keys` names the logo key.
pub const LOGO_KEY: &str = "Win+";

/// How quitting is done, for settings text.
pub const QUIT_KEYS: &str = "Alt+F4";

/// Placeholder of the agent socket setting: what an empty one uses.
pub const AGENT_DEFAULT: &str = "Windows OpenSSH agent";
pub const AGENT_HINT: &str = "Pipe of the agent used by hosts that log in with the SSH agent. Empty uses the Windows OpenSSH agent pipe, which 1Password takes over once Settings, Developer, Use the SSH agent is on in 1Password and the OpenSSH Authentication Agent service is disabled.";
pub const ONEPASSWORD_AGENT: Option<&str> = None;
pub const EDITOR_HINT: &str = "Program that opens files with Enter. Pick one below, browse, or type the full path to any .exe. Empty uses Notepad.";

/// Ctrl+V and Shift+Insert paste in the terminal, like Windows Terminal, even though plain
/// Ctrl otherwise belongs to the shell. AltGr arrives as Ctrl+Alt, so Alt rules it out.
pub fn terminal_paste(m: Modifiers, key: &str) -> bool {
    match key {
        "v" => m.control && !m.shift && !m.alt,
        "insert" => m.shift && !m.control && !m.alt,
        _ => false,
    }
}

/// Whether a key press with these modifiers types its character into a text field. AltGr
/// arrives as Ctrl+Alt and types characters (@ { } \ on German layouts).
/// A dropped file's path as cmd and PowerShell read it: double-quoted when it has a space.
pub fn quote_path(path: &str) -> String {
    if path.contains(' ') {
        format!("\"{path}\"")
    } else {
        path.to_string()
    }
}

pub fn types_char(m: Modifiers) -> bool {
    !m.platform && (!m.control || m.alt)
}

/// AltGr (Ctrl+Alt) that produced a different character than the key: send the character,
/// not a Ctrl sequence.
pub fn alt_gr(m: Modifiers, key: &str, key_char: Option<&str>) -> bool {
    m.control && m.alt && key_char.is_some_and(|c| c != key)
}

pub fn leave_terminal() {}

pub fn on_launch(_: impl Fn(Vec<String>) + 'static) {}

pub fn window_options() -> WindowOptions {
    WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some("Wiz".into()),
            appears_transparent: true,
            traffic_light_position: None,
        }),
        ..Default::default()
    }
}

pub fn blur_available() -> bool {
    let out = wiz_core::process::command("reg")
        .args([
            "query",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
            "/v",
            "EnableTransparency",
        ])
        .output();
    out.is_ok_and(|o| !String::from_utf8_lossy(&o.stdout).contains("0x0"))
}

/// Windows draws its own resize borders.
pub fn resize_handles(_: &Window) -> Vec<AnyElement> {
    Vec::new()
}

/// The title bar area lets Windows offer its window menu and snapping. Presses are handled
/// here only: gpui passes title bar presses on to the app too, and Windows acting on the
/// same double-click would maximize and restore at once.
pub fn title_bar<E: InteractiveElement>(el: E) -> E {
    el.window_control_area(WindowControlArea::Drag)
        .on_mouse_down(MouseButton::Left, |ev: &MouseDownEvent, window, cx| {
            cx.stop_propagation();
            if ev.click_count >= 2 {
                toggle_maximize(window);
            } else {
                drag(window);
            }
        })
}

/// Native areas give snap layouts and hover; the click runs the action when the native
/// hit test misses (a click Windows handles itself never reaches it).
pub fn window_button(
    el: Stateful<Div>,
    area: WindowControlArea,
    action: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    el.window_control_area(area)
        .on_click(move |_, w, cx| match area {
            WindowControlArea::Max => toggle_maximize(w),
            _ => action(w, cx),
        })
}

/// gpui's `zoom_window` only maximizes on Windows, so a second press never restores.
fn toggle_maximize(window: &Window) {
    let Some(hwnd) = hwnd(window) else {
        return;
    };
    // SAFETY: the handle comes from the live window, and both calls only take it by value.
    unsafe {
        let _ = ShowWindowAsync(
            hwnd,
            if IsZoomed(hwnd).as_bool() {
                SW_RESTORE
            } else {
                SW_MAXIMIZE
            },
        );
    }
}

fn hwnd(window: &Window) -> Option<HWND> {
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return None;
    };
    let RawWindowHandle::Win32(h) = handle.as_raw() else {
        return None;
    };
    Some(HWND(h.hwnd.get() as *mut std::ffi::c_void))
}

/// Start Windows' move loop at the cursor. It restores a maximized window only once the
/// mouse actually moves. Posted, so it runs after gpui finishes this event.
fn drag(window: &Window) {
    let Some(hwnd) = hwnd(window) else {
        return;
    };
    let mut at = POINT::default();
    // SAFETY: the handle comes from the live window, `at` outlives the call, and the calls
    // only take their arguments by value.
    unsafe {
        if GetCursorPos(&mut at).is_err() {
            return;
        }
        let _ = ReleaseCapture();
        let _ = PostMessageW(
            Some(hwnd),
            WM_SYSCOMMAND,
            WPARAM((SC_MOVE | HTCAPTION) as usize),
            LPARAM(((at.y as u16 as isize) << 16) | at.x as u16 as isize),
        );
    }
}

/// Editors offered as quick picks when installed, with where their installers put them
/// (an environment variable for the base folder, then the path below it).
const KNOWN_EDITORS: &[(&str, &[(&str, &str)])] = &[
    (
        "Visual Studio Code",
        &[
            ("LOCALAPPDATA", r"Programs\Microsoft VS Code\Code.exe"),
            ("ProgramFiles", r"Microsoft VS Code\Code.exe"),
        ],
    ),
    ("Cursor", &[("LOCALAPPDATA", r"Programs\cursor\Cursor.exe")]),
    ("Zed", &[("LOCALAPPDATA", r"Programs\Zed\Zed.exe")]),
    (
        "Sublime Text",
        &[("ProgramFiles", r"Sublime Text\sublime_text.exe")],
    ),
    ("Notepad++", &[("ProgramFiles", r"Notepad++\notepad++.exe")]),
    (
        "Windsurf",
        &[("LOCALAPPDATA", r"Programs\Windsurf\Windsurf.exe")],
    ),
    (
        "VSCodium",
        &[
            ("LOCALAPPDATA", r"Programs\VSCodium\VSCodium.exe"),
            ("ProgramFiles", r"VSCodium\VSCodium.exe"),
        ],
    ),
];

/// The .exe of a known editor, when installed. Never a .cmd or .bat launcher (like VS
/// Code's `code.cmd`): those run through cmd.exe, which would interpret a server file name.
fn editor_exe(name: &str) -> Option<PathBuf> {
    let (_, places) = KNOWN_EDITORS.iter().find(|(n, _)| *n == name)?;
    places
        .iter()
        .filter_map(|(var, rel)| Some(PathBuf::from(std::env::var_os(var)?).join(rel)))
        .find(|p| p.exists())
}

/// Known editors that are installed.
pub fn installed_editors() -> Vec<&'static str> {
    KNOWN_EDITORS
        .iter()
        .map(|(n, _)| *n)
        .filter(|n| editor_exe(n).is_some())
        .collect()
}

/// Open a local file in `app` (a known editor's name or a program), or in Notepad without
/// one. Never the file association: a server file named like a program or script would run.
pub fn open_in_editor(path: &Path, app: &str) -> std::io::Result<()> {
    let program = match app {
        "" => PathBuf::from("notepad.exe"),
        _ => editor_exe(app).unwrap_or_else(|| PathBuf::from(app)),
    };
    std::process::Command::new(program)
        .arg(path)
        .spawn()
        .map(drop)
}

/// The logged-in user, masked by "hide sensitive information".
pub fn local_user() -> Option<String> {
    std::env::var("USERNAME").ok()
}

/// Whether the system uses dark colors, and whether high contrast is on.
pub fn system_look(window: &Window) -> (bool, bool) {
    let dark = matches!(
        window.appearance(),
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    );
    let mut hc = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    // SAFETY: `hc` is a live HIGHCONTRASTW with its size set, as SPI_GETHIGHCONTRAST expects.
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            Some((&raw mut hc).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    (
        dark,
        read.is_ok() && hc.dwFlags.contains(HCF_HIGHCONTRASTON),
    )
}

const FOLDER_MENU: [(&str, &str); 2] = [
    (r"HKCU\Software\Classes\Directory\shell\Wiz", "%1"),
    (
        r"HKCU\Software\Classes\Directory\Background\shell\Wiz",
        "%V",
    ),
];

fn reg(args: &[&str]) -> std::io::Result<()> {
    let out = wiz_core::process::command("reg").args(args).output()?;
    if out.status.success() {
        return Ok(());
    }
    Err(std::io::Error::other(
        String::from_utf8_lossy(&out.stderr).trim().to_string(),
    ))
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "same signature as on macOS, where there is no menu to edit"
)]
pub fn folder_menu() -> Option<bool> {
    Some(reg(&["query", &format!(r"{}\command", FOLDER_MENU[0].0)]).is_ok())
}

pub fn set_folder_menu(on: bool) -> std::io::Result<()> {
    let exe = std::env::current_exe()?.display().to_string();
    for (key, arg) in FOLDER_MENU {
        if !on {
            reg(&["delete", key, "/f"])?;
            continue;
        }
        let command = format!("\"{exe}\" --cwd \"{arg}\"");
        reg(&["add", key, "/ve", "/d", "Open in Wiz", "/f"])?;
        reg(&[
            "add",
            key,
            "/v",
            "Icon",
            "/d",
            &format!("\"{exe}\",0"),
            "/f",
        ])?;
        reg(&[
            "add",
            &format!(r"{key}\command"),
            "/ve",
            "/d",
            &command,
            "/f",
        ])?;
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

#[expect(
    clippy::unnecessary_wraps,
    reason = "same signature as on macOS and Linux, where unpacking can fail"
)]
pub fn unpack_update(file: &Path, _: &Path) -> std::io::Result<PathBuf> {
    Ok(file.to_path_buf())
}

pub fn relaunch(target: &Path) -> std::io::Result<()> {
    let path = target.display().to_string().replace('\'', "''");
    wiz_core::process::command("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command"])
        .arg(format!(
            "Wait-Process -Id {} -ErrorAction SilentlyContinue; Start-Process -FilePath '{path}'",
            std::process::id()
        ))
        .spawn()
        .map(drop)
}

#[cfg(test)]
mod tests {
    //! Tests for `platform::windows`.

    use gpui::Modifiers;

    use super::terminal_paste;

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
        assert!(terminal_paste(mods(true, false, false), "v"));
        assert!(terminal_paste(mods(false, true, false), "insert"));
        // Ctrl+Shift+V goes through the terminal chord; AltGr (Ctrl+Alt) types a character.
        assert!(!terminal_paste(mods(true, true, false), "v"));
        assert!(!terminal_paste(mods(true, false, true), "v"));
        // Plain Insert and other Ctrl keys still reach the shell.
        assert!(!terminal_paste(Modifiers::default(), "insert"));
        assert!(!terminal_paste(mods(true, false, false), "c"));
    }
}
