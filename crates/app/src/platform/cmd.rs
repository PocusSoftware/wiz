//! Shortcuts shared by macOS and iOS, where Cmd is the shortcut key and never reaches the shell.

use gpui::{KeyBinding, Modifiers, TextSystem};

use crate::workspace::{
    NextTab, PrevTab, Quit, ResetZoom, SelectTab, ToggleFullScreen, ZoomIn, ZoomOut,
};

/// Modifiers a shortcut must hold, for settings text.
pub const MODIFIER_HINT: &str = "Cmd, Ctrl or Option";

/// How quitting is done, for settings text.
pub const QUIT_KEYS: &str = "⌘Q";

pub const ZOOM_KEYS: &str = "⌘= and ⌘- change it, ⌘0 resets it.";

/// Full screen, which a remote desktop fills on its own: the key to leave it then.
pub const FULL_SCREEN_KEYS: &str = "ctrl-cmd-f";

/// Cmd+1 to Cmd+9, which pick a tab. Literals because gpui only builds bindings from `&'static str`.
const DIGITS: [&str; 9] = [
    "cmd-1", "cmd-2", "cmd-3", "cmd-4", "cmd-5", "cmd-6", "cmd-7", "cmd-8", "cmd-9",
];

/// Shortcuts that cannot be rebound: quit, the tab bar's Ctrl+Tab and Cmd+1 to Cmd+9.
pub fn fixed_bindings() -> Vec<KeyBinding> {
    let mut keys = vec![
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("ctrl-tab", NextTab, None),
        KeyBinding::new("ctrl-shift-tab", PrevTab, None),
        KeyBinding::new("cmd-=", ZoomIn, None),
        KeyBinding::new("cmd-+", ZoomIn, None),
        KeyBinding::new("cmd--", ZoomOut, None),
        KeyBinding::new("cmd-0", ResetZoom, None),
        KeyBinding::new(FULL_SCREEN_KEYS, ToggleFullScreen, None),
    ];
    keys.extend(
        DIGITS
            .into_iter()
            .enumerate()
            .map(|(n, k)| KeyBinding::new(k, SelectTab(n), None)),
    );
    keys
}

/// Whether `keys` is one of `fixed_bindings`.
pub fn is_fixed(keys: &str) -> bool {
    matches!(
        keys,
        "cmd-q"
            | "ctrl-tab"
            | "ctrl-shift-tab"
            | "cmd-="
            | "cmd-+"
            | "cmd--"
            | "cmd-0"
            | FULL_SCREEN_KEYS
    ) || DIGITS.contains(&keys)
}

/// The keystrokes a command starts with (ids are in `shortcuts::COMMANDS`).
pub fn default_shortcut(id: &str) -> Option<&'static str> {
    Some(match id {
        "split" => "cmd-d",
        "split_menu" => "cmd-shift-d",
        "tab_menu" => "cmd-shift-m",
        "next_pane" => "cmd-]",
        "prev_pane" => "cmd-[",
        "next_tab" => "cmd-shift-]",
        "prev_tab" => "cmd-shift-[",
        "focus_tabs" => "cmd-l",
        "quick_connect" => "cmd-k",
        "snippets" => "cmd-j",
        "new_host" => "cmd-n",
        "new_local" => "cmd-shift-n",
        "settings" => "cmd-,",
        "reopen_tab" => "cmd-shift-t",
        "close_tab" => "cmd-w",
        "help" => "cmd-/",
        _ => return None,
    })
}

/// Keystrokes written the Mac way: "cmd-shift-d" is "⇧⌘D".
pub fn format_keys(keys: &str) -> String {
    let Ok(k) = gpui::Keystroke::parse_with_os(keys, super::OS) else {
        return keys.to_string();
    };
    let m = k.modifiers;
    let mut out = String::new();
    for (held, mark) in [
        (m.control, '⌃'),
        (m.alt, '⌥'),
        (m.shift, '⇧'),
        (m.platform, '⌘'),
    ] {
        if held {
            out.push(mark);
        }
    }
    out.push_str(&k.key.to_uppercase());
    out
}

/// Label of a shortcut inside a view (files, logs), like "⌘R" or "⇧⌘N".
pub fn view_shortcut(shift: bool, key: &str) -> String {
    format!("{}⌘{key}", if shift { "⇧" } else { "" })
}

pub fn terminal_shortcut(variant: bool, key: &str) -> String {
    view_shortcut(variant, key)
}

pub const PASTE_KEYS: &[&str] = &[];

/// Terminal shortcuts (copy, paste, find, ...) use Cmd, which never reaches the shell.
/// `Some(shift)` when the chord is held, `shift` picking the variant (previous match,
/// type password).
pub fn terminal_chord(m: Modifiers) -> Option<bool> {
    m.platform.then_some(m.shift)
}

/// Letters whose Cmd shortcut is the same letter's Ctrl shortcut on Windows: select all,
/// bold, copy, find, italic, open, print, reload, save, underline, cut, redo, undo. Wiz's
/// own shortcuts keep their letters (`shortcuts::taken_by`).
const CTRL_LETTERS: [&str; 13] = [
    "a", "b", "c", "f", "i", "o", "p", "r", "s", "u", "x", "y", "z",
];

/// What a Mac shortcut is on a remote Windows desktop: the keys to hold there, by
/// `desktop::keysym` name, in the order they go down. `None` for keys that go as they are.
pub fn remote_shortcut(m: Modifiers, key: &str) -> Option<Vec<&'static str>> {
    if m.control || m.function || (m.platform && m.alt) {
        return None;
    }
    let keys: &[&'static str] = match (m.platform, m.alt, key) {
        (true, _, "z") if m.shift => return Some(vec!["control", "y"]),
        (true, _, "left") => &["home"],
        (true, _, "right") => &["end"],
        (true, _, "up") => &["control", "home"],
        (true, _, "down") => &["control", "end"],
        (true, _, k) => &["control", CTRL_LETTERS.into_iter().find(|&l| l == k)?],
        (_, true, "left") => &["control", "left"],
        (_, true, "right") => &["control", "right"],
        (_, true, "backspace") => &["control", "backspace"],
        (_, true, "delete") => &["control", "delete"],
        _ => return None,
    };
    // Shift stays held: with it the shortcut selects as it moves.
    Some(
        m.shift
            .then_some("shift")
            .into_iter()
            .chain(keys.iter().copied())
            .collect(),
    )
}

/// Pasting is Cmd+V (`terminal_chord`); Ctrl+V and Shift+Insert go to the shell.
pub fn terminal_paste(_: Modifiers, _: &str) -> bool {
    false
}

/// A dropped file's path as the shell reads it: single-quoted.
pub fn quote_path(path: &str) -> String {
    wiz_core::process::shell_quote(path)
}

/// Whether a key press with these modifiers types its character into a text field (no Cmd
/// or Ctrl shortcut).
pub fn types_char(m: Modifiers) -> bool {
    !m.platform && !m.control
}

/// macOS has no AltGr: Option composes characters and is handled as Alt.
pub fn alt_gr(_: Modifiers, _: &str, _: Option<&str>) -> bool {
    false
}

/// Cmd-click opens a link in the terminal.
pub fn link_click(m: Modifiers) -> bool {
    m.platform
}

/// Whether a font family is installed or bundled. An unknown family resolves to the fallback
/// font, so a candidate exists exactly when it resolves to something else.
pub fn font_exists(ts: &TextSystem) -> impl Fn(&str) -> bool {
    let fallback = ts.resolve_font(&gpui::font("\u{1}no-such-font"));
    move |name| ts.resolve_font(&gpui::font(name.to_string())) != fallback
}

#[cfg(test)]
mod tests {
    use gpui::Modifiers;

    use super::remote_shortcut;

    #[test]
    fn mac_shortcuts_become_windows_ones() {
        let cmd = Modifiers::command();
        let cmd_shift = Modifiers::command_shift();
        let opt = Modifiers::alt();
        let opt_shift = Modifiers {
            alt: true,
            shift: true,
            ..Modifiers::default()
        };
        let cases: [(Modifiers, &str, Option<Vec<&str>>); 9] = [
            (cmd, "c", Some(vec!["control", "c"])),
            (cmd_shift, "x", Some(vec!["shift", "control", "x"])),
            (cmd_shift, "z", Some(vec!["control", "y"])),
            (cmd, "left", Some(vec!["home"])),
            (cmd_shift, "down", Some(vec!["shift", "control", "end"])),
            (opt_shift, "right", Some(vec!["shift", "control", "right"])),
            (opt, "backspace", Some(vec!["control", "backspace"])),
            // Not a Windows shortcut, and Ctrl is Ctrl already.
            (cmd, "k", None),
            (Modifiers::control(), "c", None),
        ];
        for (m, key, want) in cases {
            assert_eq!(remote_shortcut(m, key), want, "{m:?} {key}");
        }
        assert_eq!(remote_shortcut(opt, "e"), None);
    }
}
