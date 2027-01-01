//! App-wide shortcuts: the commands that can be rebound, the platform defaults and the
//! user's changes from `settings.toml`.

use gpui::{Action, App, KeyBinding, Keystroke};

use crate::platform;
use crate::workspace::{
    CloseTab, FocusTabs, NewHost, NewLocalTerminal, NextPane, NextTab, OpenSettings, PrevPane,
    PrevTab, QuickConnect, ReopenTab, ShowHelp, Snippets, SplitMenu, SplitPane, TabMenu,
};

/// Commands the user can rebind: id (the key in `settings.toml`) and the name shown.
pub const COMMANDS: &[(&str, &str)] = &[
    ("split", "Split with the same server"),
    ("split_menu", "Split with another server"),
    ("tab_menu", "Tab menu (pin, rename, merge)"),
    ("next_pane", "Next pane"),
    ("prev_pane", "Previous pane"),
    ("next_tab", "Next tab"),
    ("prev_tab", "Previous tab"),
    ("focus_tabs", "Focus the tab bar"),
    ("quick_connect", "Quick connect"),
    ("snippets", "Snippets"),
    ("new_host", "New host"),
    ("new_local", "New local terminal"),
    ("settings", "Settings"),
    ("close_tab", "Close tab or pane"),
    ("reopen_tab", "Reopen closed tab"),
    ("help", "Keyboard shortcuts"),
];

/// Commands by section, in the order shown. Every id in `COMMANDS` appears once.
pub const GROUPS: &[(&str, &[&str])] = &[
    ("Splits", &["split", "split_menu", "next_pane", "prev_pane"]),
    (
        "Tabs",
        &[
            "tab_menu",
            "next_tab",
            "prev_tab",
            "focus_tabs",
            "close_tab",
            "reopen_tab",
        ],
    ),
    (
        "App",
        &[
            "quick_connect",
            "snippets",
            "new_host",
            "new_local",
            "settings",
            "help",
        ],
    ),
];

/// A shortcut as one cap per key: "⇧⌘D" gives ⇧ ⌘ D, "Ctrl+Shift+D" gives Ctrl Shift D.
pub fn keycaps(label: &str) -> Vec<String> {
    if !label.contains('+') {
        let key = label.trim_start_matches(['⌃', '⌥', '⇧', '⌘']);
        let mut caps: Vec<String> = label[..label.len() - key.len()]
            .chars()
            .map(String::from)
            .collect();
        if !key.is_empty() {
            caps.push(key.to_string());
        }
        return caps;
    }
    let mut caps: Vec<String> = label
        .split('+')
        .filter(|k| !k.is_empty())
        .map(String::from)
        .collect();
    // "Ctrl++" is Ctrl and the plus key.
    if label.ends_with('+') {
        caps.push("+".into());
    }
    caps
}

/// The keystrokes for command `id`: the user's choice, else the platform default, `None`
/// when it has neither.
pub fn keys(id: &str) -> Option<String> {
    crate::prefs::get()
        .shortcuts()
        .get(id)
        .cloned()
        .or_else(|| platform::default_shortcut(id).map(str::to_string))
}

/// How command `id` is written for the user, like "⇧⌘D", or "none".
pub fn label(id: &str) -> String {
    keys(id).map_or_else(|| "none".into(), |k| platform::format_keys(&k))
}

/// Whether `keys` is a single keystroke that gpui can bind.
pub fn is_valid(keys: &str) -> bool {
    Keystroke::parse_with_os(keys, platform::OS)
        .is_ok_and(|k| !k.key.is_empty() && k.unparse(platform::OS) == keys)
}

/// What already uses `keys` (a command, apart from `except`, or a built-in shortcut).
pub fn taken_by(keys: &str, except: &str) -> Option<&'static str> {
    if platform::is_fixed(keys) {
        return Some("a built-in shortcut");
    }
    COMMANDS
        .iter()
        .find(|(id, _)| *id != except && self::keys(id).as_deref() == Some(keys))
        .map(|(_, name)| *name)
}

fn binding(id: &str, keys: &str, cx: &App) -> Option<KeyBinding> {
    let action: Box<dyn Action> = match id {
        "split" => Box::new(SplitPane),
        "split_menu" => Box::new(SplitMenu),
        "tab_menu" => Box::new(TabMenu),
        "next_pane" => Box::new(NextPane),
        "prev_pane" => Box::new(PrevPane),
        "next_tab" => Box::new(NextTab),
        "prev_tab" => Box::new(PrevTab),
        "focus_tabs" => Box::new(FocusTabs),
        "quick_connect" => Box::new(QuickConnect),
        "snippets" => Box::new(Snippets),
        "new_host" => Box::new(NewHost),
        "new_local" => Box::new(NewLocalTerminal),
        "settings" => Box::new(OpenSettings),
        "close_tab" => Box::new(CloseTab),
        "reopen_tab" => Box::new(ReopenTab),
        "help" => Box::new(ShowHelp),
        _ => return None,
    };
    KeyBinding::load(keys, action, None, false, None, cx).ok()
}

/// The keystrokes each command is bound to. A saved keystroke that does not parse or is
/// already taken by a built-in or an earlier command (hand-edited settings) falls back to
/// the default, and a default that is taken too leaves the command unbound.
fn resolved() -> Vec<(&'static str, String)> {
    let mut used: Vec<String> = Vec::new();
    COMMANDS
        .iter()
        .filter_map(|&(id, _)| {
            let free = |k: &String| is_valid(k) && !platform::is_fixed(k) && !used.contains(k);
            let chosen = keys(id).filter(free).or_else(|| {
                platform::default_shortcut(id)
                    .map(str::to_string)
                    .filter(free)
            })?;
            used.push(chosen.clone());
            Some((id, chosen))
        })
        .collect()
}

/// Bind the built-in shortcuts and the commands, replacing whatever was bound before.
pub fn apply(cx: &mut App) {
    cx.clear_key_bindings();
    cx.bind_keys(platform::fixed_bindings());
    // Built before binding, since parsing them reads `cx`.
    let commands: Vec<KeyBinding> = resolved()
        .iter()
        .filter_map(|(id, keys)| binding(id, keys, cx))
        .collect();
    cx.bind_keys(commands);
}

#[cfg(test)]
mod tests {
    //! Shortcut lookup: defaults, the user's changes and clashes.

    use wiz_core::config::Settings;

    use super::*;
    use crate::testing::GLOBALS;

    fn with_settings(s: Settings) -> std::sync::MutexGuard<'static, ()> {
        let guard = GLOBALS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        crate::prefs::init(s);
        guard
    }

    #[gpui::test]
    fn every_command_has_a_binding_and_a_default(cx: &mut gpui::TestAppContext) {
        let _g = with_settings(Settings::default());
        for (id, _) in COMMANDS {
            let keys = platform::default_shortcut(id);
            if let Some(keys) = keys {
                assert!(is_valid(keys), "{id}: {keys}");
                assert!(
                    cx.update(|cx| binding(id, keys, cx)).is_some(),
                    "{id} has no action"
                );
            }
        }
    }

    #[test]
    fn saved_shortcut_wins_over_the_default() {
        let _g = with_settings(Settings {
            shortcuts: Some([("split".to_string(), "ctrl-alt-j".to_string())].into()),
            ..Default::default()
        });
        assert_eq!(keys("split").as_deref(), Some("ctrl-alt-j"));
        assert_eq!(
            keys("close_tab").as_deref(),
            platform::default_shortcut("close_tab")
        );
    }

    #[test]
    fn clashes_are_found_and_the_command_itself_is_not_one() {
        let _g = with_settings(Settings::default());
        let split = platform::default_shortcut("split").unwrap();
        assert_eq!(taken_by(split, "split"), None);
        assert!(taken_by(split, "close_tab").is_some());
        assert!(taken_by("ctrl-tab", "split").is_some());
    }

    #[test]
    fn only_single_normalized_keystrokes_are_valid() {
        assert!(is_valid("ctrl-shift-d"));
        assert!(!is_valid("ctrl-k ctrl-d"));
        assert!(!is_valid(""));
        assert!(!is_valid("shift-ctrl-d"));
    }

    #[test]
    fn a_hand_edited_duplicate_is_not_bound_twice() {
        let _g = with_settings(Settings {
            shortcuts: Some(
                [
                    ("new_host".to_string(), "ctrl-alt-j".to_string()),
                    ("settings".to_string(), "ctrl-alt-j".to_string()),
                ]
                .into(),
            ),
            ..Default::default()
        });
        let bound = resolved();
        let keys: Vec<_> = bound.iter().map(|(_, k)| k).collect();
        assert!(
            keys.iter()
                .all(|k| keys.iter().filter(|o| o == &k).count() == 1)
        );
        let id = |name| {
            bound
                .iter()
                .find(|(i, _)| *i == name)
                .map(|(_, k)| k.as_str())
        };
        assert_eq!(id("new_host"), Some("ctrl-alt-j"));
        assert_eq!(id("settings"), platform::default_shortcut("settings"));
    }
}
