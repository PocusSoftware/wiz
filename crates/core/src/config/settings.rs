//! App settings (`settings.toml`), every field optional with a default.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

/// Default secret-file patterns (matched case-insensitively against a file name).
pub const DEFAULT_SECRET_FILES: &[&str] = &[
    ".env",
    ".env.*",
    "*.env",
    "*.pem",
    "*.key",
    "*.p12",
    "*.pfx",
    "id_rsa",
    "id_ed25519",
    "id_ecdsa",
    "id_dsa",
    ".netrc",
    ".npmrc",
    ".pgpass",
];

pub const BLUR_DEFAULT: u32 = 50;
pub const TINT_DEFAULT: u32 = 40;

/// Which end of the tab bar has the minimize, maximize and close buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WindowControls {
    Left,
    Right,
}

/// Light or dark colors, or the ones the system uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    System,
    Light,
    Dark,
}

/// Standard or high contrast colors, or what the system asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Contrast {
    System,
    Standard,
    High,
}

/// Optional `settings.toml` next to `hosts.enc`. Every field is optional; the getters
/// below give the defaults.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Settings {
    // Appearance
    pub appearance: Option<Appearance>,
    pub contrast: Option<Contrast>,
    pub ui_font: Option<String>,
    pub terminal_font: Option<String>,
    pub terminal_font_size: Option<f32>,
    pub animations: Option<bool>,
    /// Turns off animations, blur, the latency display and server stats, and reloads Docker
    /// and logs less often, without changing those settings.
    pub energy_saver: Option<bool>,
    /// The accent color and colored icons and status dots. Off is the gray and white theme.
    pub colorful: Option<bool>,
    /// Color of buttons, the active tab, the cursor and focus when colorful, as "#RRGGBB".
    pub accent_color: Option<String>,
    pub window_controls: Option<WindowControls>,
    /// Pure black window and terminal background for OLED screens.
    pub oled_black: Option<bool>,
    /// See-through window with the desktop blurred behind it.
    pub blur: Option<bool>,
    pub blur_amount: Option<u32>,
    pub blur_tint: Option<String>,
    pub blur_tint_amount: Option<u32>,
    /// Show each saved host's operating system logo on its card, found when connecting.
    pub show_os_logos: Option<bool>,
    /// The setting `colorful` replaced (inverted). Only read, to carry it over.
    #[serde(skip_serializing)]
    pub monochrome_icons: Option<bool>,
    /// Show the round trip to the server of the focused terminal in the tab bar.
    pub show_latency: Option<bool>,
    pub show_stats: Option<bool>,
    pub stats_cpu: Option<bool>,
    pub stats_memory: Option<bool>,
    pub stats_disk: Option<bool>,
    pub stats_network: Option<bool>,
    pub stats_uptime: Option<bool>,
    /// Tab bar buttons (settings is always there).
    pub show_split_button: Option<bool>,
    pub show_new_tab_button: Option<bool>,
    pub show_quick_connect_button: Option<bool>,
    pub show_privacy_button: Option<bool>,
    pub hide_chrome: Option<bool>,
    /// Remote desktops ask for fewer colors and less eye candy (`desktop::Quality::Fast`).
    pub desktop_performance: Option<bool>,
    // Privacy
    pub hide_sensitive: Option<bool>,
    pub mask_hosts: Option<bool>,
    pub mask_users: Option<bool>,
    /// Mask the names given to saved hosts (the Name field).
    pub mask_names: Option<bool>,
    pub mask_ipv4: Option<bool>,
    pub mask_ipv6: Option<bool>,
    /// Mask port numbers (`host:2222`, `ssh -p 2222`, `Port 22`).
    pub mask_ports: Option<bool>,
    /// Mask values of `PASSWORD=...` / `token: ...` style assignments in output.
    pub mask_secrets: Option<bool>,
    /// Mask the names and IDs of containers seen in Docker tabs.
    pub mask_containers: Option<bool>,
    /// Hide secret files (see `secret_file_patterns`) from file lists.
    pub hide_secret_files: Option<bool>,
    /// Extra words to mask everywhere.
    pub extra_mask: Option<Vec<String>>,
    pub secret_file_patterns: Option<Vec<String>>,
    // Files
    pub show_dotfiles: Option<bool>,
    pub rsync_hint_files: Option<u32>,
    pub rsync_hint_mb: Option<u32>,
    /// Run large local/server transfers with rsync when both sides have it.
    pub use_rsync: Option<bool>,
    /// Speed limit for file transfers (SFTP and rsync) in KB/s, 0 for none.
    pub transfer_limit_kbps: Option<u32>,
    /// Transfers that run at the same time, the rest wait in the queue.
    pub max_transfers: Option<u32>,
    /// Program that opens files edited from a server (`open -a`), empty for the system default.
    pub editor_app: Option<String>,
    /// Upload a file opened from a server again whenever it is saved.
    pub auto_upload_edits: Option<bool>,
    // Logs, Docker, terminal, network
    pub log_refresh_secs: Option<u32>,
    pub log_tail_lines: Option<u32>,
    pub docker_refresh_secs: Option<u32>,
    pub terminal_scrollback: Option<u32>,
    pub keepalive_secs: Option<u32>,
    /// Ask before closing a tab or pane that holds an SSH session.
    pub confirm_close: Option<bool>,
    /// Look for a newer release on GitHub now and then.
    pub check_updates: Option<bool>,
    pub show_whats_new: Option<bool>,
    /// Reconnect a terminal on its own after the connection drops (network loss, reboot).
    pub auto_reconnect: Option<bool>,
    pub restore_sessions: Option<bool>,
    /// Close a terminal tab or pane when its shell exits (`exit`, Ctrl+D).
    pub close_on_exit: Option<bool>,
    /// Refuse to quit while sessions are open.
    pub block_quit: Option<bool>,
    /// Give up connecting after this many seconds (0 waits forever).
    pub connect_timeout_secs: Option<u32>,
    // Experimental
    /// Most terminals in one split tab.
    pub max_splits: Option<u32>,
    // Keyboard
    /// Shortcuts the user changed: command id to keystrokes like "cmd-shift-d".
    pub shortcuts: Option<BTreeMap<String, String>>,
    // Credentials
    /// Where passwords and passphrases are kept: `keychain` or `file` (encrypted
    /// `secrets.toml`, unlocked with a master password).
    pub secret_store: Option<String>,
    /// Socket (a pipe on Windows) of the ssh-agent for agent hosts, empty for the default.
    pub agent_socket: Option<String>,
    pub key_type_hint: Option<bool>,
    pub last_seen_version: Option<String>,
}

macro_rules! getters {
    ($($name:ident: $ty:ty = $default:expr;)*) => {
        impl Settings {
            $(pub fn $name(&self) -> $ty { self.$name.clone().unwrap_or_else(|| $default) })*
        }
    };
}

getters! {
    appearance: Appearance = Appearance::System;
    contrast: Contrast = Contrast::System;
    terminal_font_size: f32 = 13.0;
    animations: bool = true;
    energy_saver: bool = false;
    colorful: bool = true;
    accent_color: String = "#3a63ec".into();
    window_controls: WindowControls = WindowControls::Right;
    oled_black: bool = false;
    blur: bool = false;
    blur_amount: u32 = BLUR_DEFAULT;
    blur_tint: String = String::new();
    blur_tint_amount: u32 = TINT_DEFAULT;
    show_os_logos: bool = true;
    show_latency: bool = false;
    show_stats: bool = false;
    stats_cpu: bool = true;
    stats_memory: bool = true;
    stats_disk: bool = true;
    stats_network: bool = true;
    stats_uptime: bool = true;
    show_split_button: bool = true;
    show_new_tab_button: bool = true;
    show_quick_connect_button: bool = true;
    show_privacy_button: bool = true;
    hide_chrome: bool = false;
    desktop_performance: bool = false;
    hide_sensitive: bool = false;
    mask_hosts: bool = true;
    mask_users: bool = true;
    mask_names: bool = false;
    mask_ipv4: bool = true;
    mask_ipv6: bool = true;
    mask_ports: bool = true;
    mask_secrets: bool = true;
    mask_containers: bool = true;
    hide_secret_files: bool = true;
    extra_mask: Vec<String> = Vec::new();
    secret_file_patterns: Vec<String> = DEFAULT_SECRET_FILES.iter().map(ToString::to_string).collect();
    show_dotfiles: bool = false;
    rsync_hint_files: u32 = 500;
    rsync_hint_mb: u32 = 1024;
    use_rsync: bool = true;
    transfer_limit_kbps: u32 = 0;
    max_transfers: u32 = 2;
    editor_app: String = String::new();
    auto_upload_edits: bool = true;
    log_refresh_secs: u32 = 2;
    log_tail_lines: u32 = 2000;
    docker_refresh_secs: u32 = 5;
    terminal_scrollback: u32 = 10_000;
    keepalive_secs: u32 = 30;
    confirm_close: bool = true;
    check_updates: bool = true;
    show_whats_new: bool = true;
    block_quit: bool = true;
    auto_reconnect: bool = true;
    restore_sessions: bool = false;
    close_on_exit: bool = true;
    connect_timeout_secs: u32 = 15;
    max_splits: u32 = 4;
    shortcuts: BTreeMap<String, String> = BTreeMap::new();
    secret_store: String = "keychain".into();
    agent_socket: String = String::new();
    key_type_hint: bool = true;
}

/// What energy saver turns off or slows down, on top of the saved settings.
impl Settings {
    pub fn animate(&self) -> bool {
        self.animations() && !self.energy_saver()
    }

    pub fn latency_shown(&self) -> bool {
        self.show_latency() && !self.energy_saver()
    }

    pub fn stats_shown(&self) -> bool {
        self.show_stats() && !self.energy_saver()
    }

    pub fn blur_shown(&self) -> bool {
        self.blur() && !self.energy_saver()
    }

    pub fn docker_poll_secs(&self) -> u32 {
        self.docker_refresh_secs()
            .max(if self.energy_saver() { 15 } else { 1 })
    }

    pub fn log_poll_secs(&self) -> u32 {
        self.log_refresh_secs()
            .max(if self.energy_saver() { 5 } else { 1 })
    }
}

impl Settings {
    /// Write to `settings.toml` (atomic rename, creates the folder).
    pub fn save(&self) -> Result<()> {
        // Always written, so `parse` only carries over files from before the setting.
        let out = Self {
            colorful: Some(self.colorful()),
            ..self.clone()
        };
        let s = toml::to_string_pretty(&out).map_err(|e| Error::Config(e.to_string()))?;
        crate::write_private(&crate::config_dir()?.join("settings.toml"), s.as_bytes())
    }

    pub fn load() -> Self {
        let Ok(dir) = crate::config_dir() else {
            return Self::default();
        };
        let path = dir.join("settings.toml");
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| Self::parse(&s))
            .unwrap_or_default()
    }

    /// Read `settings.toml` text. Files from before `colorful` keep their look through
    /// `monochrome_icons`.
    pub fn parse(text: &str) -> Option<Self> {
        let mut s: Self = toml::from_str(text).ok()?;
        s.colorful = s.colorful.or(s.monochrome_icons.take().map(|mono| !mono));
        Some(s)
    }
}
