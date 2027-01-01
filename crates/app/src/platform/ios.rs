//! iOS: Cmd shortcuts for hardware keyboards, one full-screen window, no local shell,
//! editors, command line tool or self-update.

use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, App, Div, Entity, InteractiveElement, Stateful, StatefulInteractiveElement, Window,
    WindowAppearance, WindowControlArea, WindowOptions,
};

pub use super::cmd::{
    FULL_SCREEN_KEYS, MODIFIER_HINT, PASTE_KEYS, QUIT_KEYS, ZOOM_KEYS, alt_gr, default_shortcut,
    fixed_bindings, font_exists, format_keys, is_fixed, link_click, quote_path, remote_shortcut,
    terminal_chord, terminal_paste, terminal_shortcut, types_char, view_shortcut,
};
use crate::workspace::Workspace;

pub const OS: gpui::OperatingSystem = gpui::OperatingSystem::Ios;

/// The app fills the screen as one window: no window buttons, no quitting, nothing behind it.
pub const DESKTOP: bool = false;

/// Input is touch: typing arrives from the on-screen keyboard as text, not key presses,
/// and there is no right click.
pub const TOUCH: bool = true;

pub const RSYNC: bool = false;

/// Apps can't start processes or open files in other apps here: no shell, Docker, editor
/// or SSH agent on this device.
pub const LOCAL_SHELL: bool = false;

/// Installs come from the App Store or Xcode, not from GitHub releases.
pub const UPDATES: bool = false;

pub const AGENT_DEFAULT: &str = "SSH_AUTH_SOCK";
pub const AGENT_HINT: &str = "Socket of the agent used by hosts that log in with the SSH agent.";
pub const ONEPASSWORD_AGENT: Option<&str> = None;
pub const EDITOR_HINT: &str = "Files can't be opened in other apps on iOS.";

pub fn leave_terminal() {}

pub fn on_launch(_: impl Fn(Vec<String>) + 'static) {}

pub fn window_options() -> WindowOptions {
    WindowOptions::default()
}

pub fn blur_available() -> bool {
    false
}

pub fn resize_handles(_: &Window) -> Vec<AnyElement> {
    Vec::new()
}

pub fn on_window_open(_: &mut Window, _: &Entity<Workspace>, _: &mut App) {}

/// The window fills the screen and never moves.
pub fn title_bar<E: InteractiveElement>(el: E) -> E {
    el
}

pub fn window_button(
    el: Stateful<Div>,
    _: WindowControlArea,
    action: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    el.on_click(move |_, w, cx| action(w, cx))
}

pub fn installed_editors() -> Vec<&'static str> {
    Vec::new()
}

pub fn open_in_editor(_: &Path, _: &str) -> std::io::Result<()> {
    Err(std::io::Error::other(
        "Files can't be opened in other apps on iOS",
    ))
}

pub fn local_user() -> Option<String> {
    None
}

/// Whether the system uses dark colors. gpui has no high contrast setting on iOS.
pub fn system_look(window: &Window) -> (bool, bool) {
    let dark = matches!(
        window.appearance(),
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    );
    (dark, false)
}

pub fn folder_menu() -> Option<bool> {
    None
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "same signature as on Windows, where writing the registry can fail"
)]
pub fn set_folder_menu(_: bool) -> std::io::Result<()> {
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

/// Updates come through the App Store or a fresh install, never from inside the app.
pub fn update_target() -> Option<PathBuf> {
    None
}

pub fn unpack_update(_: &Path, _: &Path) -> std::io::Result<PathBuf> {
    Err(std::io::Error::other("Wiz can't update itself on iOS"))
}

pub fn relaunch(_: &Path) -> std::io::Result<()> {
    Err(std::io::Error::other("Wiz can't update itself on iOS"))
}
