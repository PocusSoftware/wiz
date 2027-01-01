//! What each settings page shows.

use super::*;

macro_rules! toggle {
    ($cx:ident, $s:ident.$field:ident, $id:literal, $label:literal, $desc:expr $(,)?) => {
        Self::toggle(
            $id,
            $label,
            $desc,
            $s.$field(),
            |s, v| s.$field = Some(v),
            $cx,
        )
    };
}

impl SettingsView {
    fn options<T: Copy + PartialEq + 'static>(
        current: T,
        choices: &[(&'static str, &'static str, T)],
        set: fn(&mut Settings, T),
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        div()
            .flex()
            .gap_1()
            .children(choices.iter().map(|&(id, name, value)| {
                if current == value {
                    primary_button(id, name)
                } else {
                    button(id, name)
                }
                .on_click(cx.listener(move |t, _, _, cx| t.apply(cx, move |s| set(s, value))))
            }))
    }

    /// The rows of the current page.
    pub(super) fn page(&self, cx: &mut Context<Self>) -> gpui::Div {
        let s = prefs::get();
        let d = div().flex().flex_col();
        match self.category {
            Category::Appearance => self.appearance_page(&s, cx),
            Category::Privacy => self.privacy_page(&s, cx),
            Category::Passwords => d.child(self.credentials(cx)),
            Category::Shortcuts => d.child(self.shortcut_rows(cx)),
            Category::Snippets => d.child(self.snippet_rows(cx)),
            Category::Files => self.files_page(&s, cx),
            Category::LogsDocker => self.logs_docker_page(&s, cx),
            Category::TerminalNetwork => self.terminal_network_page(&s, cx),
            Category::Experimental => self.experimental_page(&s, cx),
        }
    }

    fn appearance_page(&self, s: &Settings, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .flex()
            .flex_col()
            .child(Self::row(
                "Theme",
                "Light or dark colors. System follows the system setting.",
                Self::options(
                    s.appearance(),
                    &[
                        ("a-theme-system", "System", Appearance::System),
                        ("a-theme-light", "Light", Appearance::Light),
                        ("a-theme-dark", "Dark", Appearance::Dark),
                    ],
                    |s, v| s.appearance = Some(v),
                    cx,
                ),
            ))
            .child(Self::row(
                "Contrast",
                "Stronger text and borders. System follows the system \
                 accessibility setting.",
                Self::options(
                    s.contrast(),
                    &[
                        ("a-contrast-system", "System", Contrast::System),
                        ("a-contrast-standard", "Standard", Contrast::Standard),
                        ("a-contrast-high", "High", Contrast::High),
                    ],
                    |s, v| s.contrast = Some(v),
                    cx,
                ),
            ))
            .child(Self::row(
                "Accent color",
                "Buttons, the active tab, the cursor and focus. Gray leaves out color \
                 everywhere, status dots included.",
                self.accent.clone(),
            ))
            .child(toggle!(
                cx,
                s.oled_black,
                "a-oled",
                "OLED black",
                "Pure black behind the window and terminals of the dark \
                 theme, so OLED screens switch those pixels off.",
            ))
            .when(crate::platform::DESKTOP, |d| {
                d.child(if crate::platform::blur_available() {
                    toggle!(
                        cx,
                        s.blur,
                        "a-blur",
                        "Blurred background",
                        "A see-through window with the desktop blurred behind it.",
                    )
                } else {
                    Self::row(
                        "Blurred background",
                        "Needs Transparency effects in Windows Settings, Personalization, Colors. \
                         Turn it on and reopen Settings.",
                        div(),
                    )
                })
                .child(
                    Self::row(
                        "Blur strength",
                        "How much of the desktop shows through. It snaps to the mark, the default.",
                        self.blur.clone(),
                    )
                    .when(!s.blur(), |d| d.opacity(0.45)),
                )
                .child(
                    Self::row(
                        "Blur tint",
                        "A color mixed into the see-through window.",
                        self.tint.clone(),
                    )
                    .when(!s.blur(), |d| d.opacity(0.45)),
                )
                .child(
                    Self::row(
                        "Tint strength",
                        "How strong the tint is. It snaps to the mark, the default.",
                        self.tint_amount.clone(),
                    )
                    .when(!s.blur() || s.blur_tint().is_empty(), |d| d.opacity(0.45)),
                )
            })
            .when(crate::platform::DESKTOP, |d| {
                d.child(Self::row(
                    "Window buttons",
                    "Which end of the tab bar has minimize, maximize and close.",
                    Self::options(
                        s.window_controls(),
                        &[
                            ("Left", "Left", WindowControls::Left),
                            ("Right", "Right", WindowControls::Right),
                        ],
                        |s, v| s.window_controls = Some(v),
                        cx,
                    ),
                ))
            })
            .child(toggle!(
                cx,
                s.show_os_logos,
                "a-os-logos",
                "Server logos",
                "The operating system logo found when connecting, like Ubuntu \
                 or NixOS. A logo picked in the host form always shows.",
            ))
            .child(toggle!(
                cx,
                s.animations,
                "a-anim",
                "Animations",
                "Short fades and slides for dialogs, menus and pages.",
            ))
            .child(toggle!(
                cx,
                s.energy_saver,
                "a-energy",
                "Energy saver",
                "Turns off animations, blur, the latency display and server stats, and \
                 reloads Docker and logs less often. Those settings stay as they are.",
            ))
            .child(self.text(
                "Interface font",
                "Family name. Applies after a restart.",
                &self.ui_font,
            ))
            .child(self.text(
                "Terminal font",
                "Family name. Applies after a restart.",
                &self.terminal_font,
            ))
            .child(Self::group("Tab bar"))
            .child(toggle!(
                cx,
                s.show_latency,
                "a-latency",
                "Show latency",
                "The round trip to the server of the terminal in front, like 42 ms.",
            ))
            .child(toggle!(
                cx,
                s.show_new_tab_button,
                "a-new-tab-btn",
                "New tab button",
                "Opens a terminal on this computer from the tab bar.",
            ))
            .child(toggle!(
                cx,
                s.show_split_button,
                "a-split-btn",
                "Split button",
                "Splits the terminal in front. The shortcut keeps working without it.",
            ))
            .child(toggle!(
                cx,
                s.show_quick_connect_button,
                "a-quick-btn",
                "Quick connect button",
                "The shortcut keeps working without it.",
            ))
            .child(toggle!(
                cx,
                s.show_privacy_button,
                "a-privacy-btn",
                "Privacy button",
                "The eye that hides hosts, users and ports. The setting stays \
                 under Privacy.",
            ))
    }

    fn privacy_page(&self, s: &Settings, cx: &mut Context<Self>) -> gpui::Div {
        let d = div().flex().flex_col();

        let on = s.hide_sensitive();
        // Dimmed, not disabled: options can still be set up while the switch is off.
        let options = div()
            .flex()
            .flex_col()
            .when(!on, |d| d.opacity(0.45))
            .child(Self::group("What to mask"))
            .child(toggle!(
                cx,
                s.mask_hosts,
                "p-hosts",
                "Hostnames",
                "Saved hosts' addresses, wherever they appear.",
            ))
            .child(toggle!(
                cx,
                s.mask_users,
                "p-users",
                "Usernames",
                "Saved users and your macOS user.",
            ))
            .child(toggle!(
                cx,
                s.mask_names,
                "p-names",
                "Host names",
                "The names you gave saved hosts, like in the list and tab titles.",
            ))
            .child(toggle!(
                cx,
                s.mask_ipv4,
                "p-v4",
                "IPv4 addresses",
                "Any address like 10.0.0.5, even unsaved ones.",
            ))
            .child(toggle!(
                cx,
                s.mask_ipv6,
                "p-v6",
                "IPv6 addresses",
                "Full and compressed forms, ::1, zone ids (fe80::1%en0).",
            ))
            .child(toggle!(
                cx,
                s.mask_ports,
                "p-ports",
                "Ports",
                "After addresses and saved hosts (host:2222), ssh -p 2222, \
                 Port 22, PORT=3000.",
            ))
            .child(toggle!(
                cx,
                s.mask_secrets,
                "p-sec",
                "Secret values",
                "The value in PASSWORD=..., token: ..., \"api_key\": \"...\" lines.",
            ))
            .child(toggle!(
                cx,
                s.mask_containers,
                "p-containers",
                "Containers",
                "Names and IDs of the containers listed in Docker tabs, wherever \
                 they appear.",
            ))
            .child(self.text(
                "Extra words",
                "Comma separated, 3+ letters, case-insensitive (project or \
                 client names).",
                &self.extra_mask,
            ))
            .child(Self::group("Files"))
            .child(toggle!(
                cx,
                s.hide_secret_files,
                "p-files",
                "Hide secret files",
                "Leave files matching the patterns below out of file lists.",
            ))
            .child(self.text(
                "Secret file patterns",
                "Comma separated. * matches any run, ? one character.",
                &self.patterns,
            ));
        d.child(toggle!(
            cx,
            s.hide_sensitive,
            "p-hide",
            "Hide sensitive information",
            if on {
                "On. Everything below is masked."
            } else {
                "Off. Turn on to apply the options below."
            },
        ))
        .child(options)
    }

    fn files_page(&self, s: &Settings, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .flex()
            .flex_col()
            .child(toggle!(
                cx,
                s.show_dotfiles,
                "f-dot",
                "Show dotfiles by default",
                "Initial state of the eye button in each pane.",
            ))
            .child(Self::row(
                "Transfer speed limit",
                "For SFTP and rsync transfers. Changes apply to running transfers too.",
                Self::transfer_limit(s.transfer_limit_kbps(), cx),
            ))
            .when(crate::platform::LOCAL_SHELL, |d| {
                d.child(self.editor_field(cx))
                    .child(self.editor_picks(&s.editor_app(), cx))
                    .child(toggle!(
                        cx,
                        s.auto_upload_edits,
                        "f-autoup",
                        "Upload edited files on save",
                        "Files opened from a server are uploaded again each time they \
                         are saved.",
                    ))
            })
            .child(Self::stepper(
                "f-par",
                "Parallel transfers",
                "More than this wait in the queue. Pause and resume are on \
                 each transfer.",
                s.max_transfers(),
                (1, 8, 1, ""),
                |s, v| s.max_transfers = Some(v),
                cx,
            ))
            // rsync and its hint exist only where the rsync bridge does.
            .when(crate::platform::RSYNC, |d| {
                d.child(toggle!(
                    cx,
                    s.use_rsync,
                    "f-rsync",
                    "Use rsync for large transfers",
                    "Between this Mac and a server, when both have rsync \
                 installed. It runs over Wiz's own connection, so password \
                 hosts work too. Otherwise files go over SFTP.",
                ))
                .child(Self::stepper(
                    "f-rfiles",
                    "Large transfer from",
                    "Number of files in a transfer.",
                    s.rsync_hint_files(),
                    (50, 100_000, 50, "files"),
                    |s, v| s.rsync_hint_files = Some(v),
                    cx,
                ))
                .child(Self::stepper(
                    "f-rmb",
                    "...or from",
                    "Total size of a transfer.",
                    s.rsync_hint_mb(),
                    (64, 102_400, 64, "MB"),
                    |s, v| s.rsync_hint_mb = Some(v),
                    cx,
                ))
            })
    }

    fn logs_docker_page(&self, s: &Settings, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .flex()
            .flex_col()
            .child(Self::stepper(
                "l-refresh",
                "Log auto-scroll refresh",
                "How often followed logs reload.",
                s.log_refresh_secs(),
                (1, 60, 1, "s"),
                |s, v| s.log_refresh_secs = Some(v),
                cx,
            ))
            .child(Self::stepper(
                "l-tail",
                "Log lines to load",
                "Newest lines fetched per refresh.",
                s.log_tail_lines(),
                (100, 50_000, 100, "lines"),
                |s, v| s.log_tail_lines = Some(v),
                cx,
            ))
            .child(Self::stepper(
                "d-refresh",
                "Container list refresh",
                "How often the Docker panel reloads.",
                s.docker_refresh_secs(),
                (1, 60, 1, "s"),
                |s, v| s.docker_refresh_secs = Some(v),
                cx,
            ))
    }

    fn terminal_network_page(&self, s: &Settings, cx: &mut Context<Self>) -> gpui::Div {
        let page = div()
            .flex()
            .flex_col()
            .child(self.zoom_row(s, cx))
            .child(Self::stepper(
                "t-scroll",
                "Scrollback",
                "Lines kept per terminal. Applies to new terminals.",
                s.terminal_scrollback(),
                (1_000, 200_000, 1_000, "lines"),
                |s, v| s.terminal_scrollback = Some(v),
                cx,
            ))
            .child(Self::stepper(
                "n-keep",
                "SSH keep-alive",
                "Seconds between keep-alive probes, 0 turns them off. Applies \
                 to new connections.",
                s.keepalive_secs(),
                (0, 600, 5, "s"),
                |s, v| s.keepalive_secs = Some(v),
                cx,
            ));
        let page = page
            .child(toggle!(
                cx,
                s.confirm_close,
                "n-confirm",
                "Ask before closing a session",
                "Confirm before a terminal, files or Docker tab (or a split \
                 pane) on a server is closed."
            ))
            .when(crate::platform::UPDATES, |d| {
                d.child(toggle!(
                    cx,
                    s.check_updates,
                    "n-updates",
                    "Check for updates",
                    "Looks for a new Wiz release on GitHub at start and every 6 hours, and \
                     offers it in the tab bar."
                ))
            })
            .child(toggle!(
                cx,
                s.show_whats_new,
                "n-whats-new",
                "Show what's new after updates",
                "The first start of a new version lists what changed in it."
            ))
            .child(toggle!(
                cx,
                s.auto_reconnect,
                "n-reconnect",
                "Reconnect lost terminals",
                "When a connection drops or the server reboots, keep retrying \
                 and reopen the terminal in the same tab."
            ))
            .child(toggle!(
                cx,
                s.close_on_exit,
                "n-exit",
                "Close terminal when the shell exits",
                "Typing exit or pressing Ctrl+D closes the tab, or the pane of a split."
            ))
            .when(crate::platform::DESKTOP, |d| {
                let hint = format!(
                    "Quit ({} or the window close button) is refused while a \
                     terminal, files or Docker tab on a server is open.",
                    crate::platform::QUIT_KEYS
                );
                d.child(toggle!(
                    cx,
                    s.restore_sessions,
                    "n-restore",
                    "Restore terminals on launch",
                    "Save terminal layouts and history encrypted on quit. Reopen local shells and reconnect saved hosts on launch."
                )).child(toggle!(
                    cx,
                    s.block_quit,
                    "n-quit",
                    "Block quitting with open sessions",
                    &hint
                ))
            });
        page.children(self.folder_menu.map(|on| {
            Self::row(
                "Open in Wiz in the folder menu",
                "Adds Open in Wiz to the right-click menu of folders, which opens a local \
                     terminal there.",
                checkbox("n-folder-menu", on, "").on_click(cx.listener(
                    move |t, _: &ClickEvent, _, cx| {
                        t.set_integration(Integration::FolderMenu, Some(!on), cx);
                    },
                )),
            )
        }))
        .children(self.cli_command.map(|on| {
            Self::row(
                "wiz command in the terminal",
                "Lets you type wiz . in a terminal to open a local terminal tab in that folder.",
                checkbox("n-cli-command", on, "").on_click(cx.listener(
                    move |t, _: &ClickEvent, _, cx| {
                        t.set_integration(Integration::CliCommand, Some(!on), cx);
                    },
                )),
            )
        }))
        .child(Self::stepper(
            "n-timeout",
            "Connect timeout",
            "Give up on a connection that takes longer than this. 0 turns \
                 it off and waits until you cancel. Time spent on the host \
                 key prompt doesn't count.",
            s.connect_timeout_secs(),
            (0, 300, 5, "s"),
            |s, v| s.connect_timeout_secs = Some(v),
            cx,
        ))
    }

    fn experimental_page(&self, s: &Settings, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .flex()
            .flex_col()
            .child(Self::stepper(
                "x-splits",
                "Terminals per tab",
                "Most split terminals in one tab. Panes go in a grid and get \
                 small quickly, and each one is its own connection. Tabs \
                 already open keep their panes.",
                s.max_splits(),
                (2, 16, 1, ""),
                |s, v| s.max_splits = Some(v),
                cx,
            ))
            .child(toggle!(
                cx,
                s.desktop_performance,
                "x-desktop-performance",
                "Remote desktop performance mode",
                "VNC and RDP desktops use 16 bit color, and RDP turns off the wallpaper, \
                 themes, animations and font smoothing. Less to send on a slow link. Applies \
                 to desktops opened after the change.",
            ))
            .child(toggle!(
                cx,
                s.hide_chrome,
                "x-hide-chrome",
                "Terminal only",
                "Hides the tab bar, window buttons and pane titles while a tab is open, so \
                 the terminal fills the window. Home and settings keep the bar, and \
                 shortcuts keep working.",
            ))
            .child(toggle!(
                cx,
                s.show_stats,
                "x-stats",
                "Server stats",
                "A bar under the terminal in front with its server's CPU, memory, disk, \
                 network and uptime. Linux, macOS and BSD servers, nothing is installed on them.",
            ))
            .children(
                [
                    toggle!(
                        cx,
                        s.stats_cpu,
                        "x-stats-cpu",
                        "CPU",
                        "How busy the processor is."
                    ),
                    toggle!(
                        cx,
                        s.stats_memory,
                        "x-stats-memory",
                        "Memory",
                        "Memory in use out of all of it."
                    ),
                    toggle!(
                        cx,
                        s.stats_disk,
                        "x-stats-disk",
                        "Disk",
                        "Space used on /. Read once a minute."
                    ),
                    toggle!(
                        cx,
                        s.stats_network,
                        "x-stats-network",
                        "Network",
                        "Download and upload per second."
                    ),
                    toggle!(
                        cx,
                        s.stats_uptime,
                        "x-stats-uptime",
                        "Uptime",
                        "How long the server has been running."
                    ),
                ]
                .map(|row| row.when(!s.show_stats(), |d| d.opacity(0.45))),
            )
    }
}
