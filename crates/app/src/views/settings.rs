//! Settings page: every behavior that can be configured, saved as you change it.

mod nav;
mod pages;
mod shortcuts;
mod snippets;
#[cfg(test)]
mod tests;

use gpui::{
    ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, IntoElement,
    KeyDownEvent, PathPromptOptions, Render, SharedString, Window, div, prelude::*, px,
};
use wiz_core::config::{
    Appearance, BLUR_DEFAULT, Contrast, Settings, Snippets, TINT_DEFAULT, WindowControls,
};
use wiz_core::secrets::{self, Store};

use crate::prefs;
use crate::privacy;
use crate::theme::*;
use crate::widgets::accent::{AccentEvent, AccentPicker, Target};
use crate::widgets::input::{InputEvent, TextInput};
use crate::widgets::slider::{Slider, SliderEvent};
use crate::widgets::{button, checkbox, icon_button, keyboard, primary_button};

/// Emitted after any change so the rest of the app can refresh. The secret store actions
/// need the master password dialog and the host list, so the root view handles them.
pub enum SettingsEvent {
    Changed,
    SwitchStore(Store),
    Unlock,
    Lock,
    ChangeMaster,
    /// Escape: back to the page Settings was opened from.
    Close,
    OpenUpdate,
    ShowWelcome,
    ShowWhatsNew,
    Import,
    /// A message for the status line, and whether it is an error.
    Notify(String, bool),
}

#[derive(Debug, Clone, PartialEq)]
enum UpdateCheck {
    Checking,
    Found(String),
}

impl EventEmitter<SettingsEvent> for SettingsView {}

/// One page of settings, picked in the list on the left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Category {
    Appearance,
    Privacy,
    Passwords,
    Shortcuts,
    Snippets,
    Files,
    LogsDocker,
    TerminalNetwork,
    Experimental,
}

impl Category {
    pub const ALL: [Category; 9] = [
        Category::Appearance,
        Category::Privacy,
        Category::Passwords,
        Category::Shortcuts,
        Category::Snippets,
        Category::Files,
        Category::LogsDocker,
        Category::TerminalNetwork,
        Category::Experimental,
    ];

    /// Shortcuts need key presses, which an on-screen keyboard doesn't send.
    pub fn available(self) -> bool {
        self != Category::Shortcuts || !crate::platform::TOUCH
    }

    pub fn name(self) -> &'static str {
        match self {
            Category::Appearance => "Appearance",
            Category::Privacy => "Privacy",
            Category::Passwords => "Passwords",
            Category::Shortcuts => "Shortcuts",
            Category::Snippets => "Snippets",
            Category::Files => "Files (SFTP)",
            Category::LogsDocker => "Logs and Docker",
            Category::TerminalNetwork => "Terminal and network",
            Category::Experimental => "Experimental",
        }
    }
}

pub struct SettingsView {
    focus: FocusHandle,
    /// The page shown. It stays while Settings is closed and opened again.
    category: Category,
    /// In a compact window, a page was picked and shows in place of the list.
    picked: bool,
    ui_font: Entity<TextInput>,
    terminal_font: Entity<TextInput>,
    extra_mask: Entity<TextInput>,
    patterns: Entity<TextInput>,
    editor: Entity<TextInput>,
    agent_socket: Entity<TextInput>,
    onepassword: Option<&'static str>,
    /// Filters the list on the shortcuts page.
    shortcut_search: Entity<TextInput>,
    /// "Reset to defaults" was clicked and waits for a yes.
    confirm_reset: bool,
    update_check: Option<UpdateCheck>,
    accent: Entity<AccentPicker>,
    tint: Entity<AccentPicker>,
    blur: Entity<Slider>,
    tint_amount: Entity<Slider>,
    /// Known editors that are installed (`platform::installed_editors`).
    editors: Vec<&'static str>,
    error: Option<SharedString>,
    /// The command whose shortcut is being typed, and the hold that keeps its keystrokes
    /// from running anything meanwhile.
    recording: Option<(&'static str, gpui::Subscription)>,
    /// Why the last typed shortcut was refused.
    shortcut_note: Option<SharedString>,
    snippets: Snippets,
    snippet_name: Entity<TextInput>,
    snippet_command: Entity<TextInput>,
    /// Index of the snippet the form is editing, `None` when it adds a new one.
    editing: Option<usize>,
    /// Whether "Open in Wiz" is in the folder menu, `None` where the OS has no such menu.
    folder_menu: Option<bool>,
    cli_command: Option<bool>,
}

#[derive(Clone, Copy)]
enum Integration {
    FolderMenu,
    CliCommand,
}

impl Integration {
    fn state(self) -> Option<bool> {
        match self {
            Self::FolderMenu => crate::platform::folder_menu(),
            Self::CliCommand => crate::platform::cli_command(),
        }
    }

    fn set(self, on: bool) -> std::io::Result<()> {
        match self {
            Self::FolderMenu => crate::platform::set_folder_menu(on),
            Self::CliCommand => crate::platform::set_cli_command(on),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::FolderMenu => "Folder menu",
            Self::CliCommand => "wiz command",
        }
    }
}

fn unquote(s: &str) -> &str {
    s.strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(s)
}

fn split_list(s: &str) -> Vec<String> {
    s.split(',')
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect()
}

impl SettingsView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let make = |placeholder: &str, cx: &mut Context<Self>| {
            cx.new(|cx| TextInput::new(placeholder, false, cx))
        };
        let mut this = Self {
            focus: cx.focus_handle(),
            category: Category::Appearance,
            picked: false,
            ui_font: make("IBM Plex Sans", cx),
            terminal_font: make("JetBrainsMono Nerd Font", cx),
            extra_mask: make("project-name, client-name", cx),
            patterns: make(".env, *.pem", cx),
            editor: make("System default", cx),
            agent_socket: make(crate::platform::AGENT_DEFAULT, cx),
            onepassword: crate::platform::ONEPASSWORD_AGENT
                .filter(|p| wiz_core::config::expand_home(p).exists()),
            shortcut_search: make("Search shortcuts", cx),
            accent: cx.new(|cx| AccentPicker::new(Target::Accent, 20., cx)),
            tint: cx.new(|cx| AccentPicker::new(Target::BlurTint, 20., cx)),
            blur: cx.new(|_| Slider::new(prefs::get().blur_amount(), BLUR_DEFAULT, 160.)),
            tint_amount: cx
                .new(|_| Slider::new(prefs::get().blur_tint_amount(), TINT_DEFAULT, 160.)),
            confirm_reset: false,
            update_check: None,
            editors: crate::platform::installed_editors(),
            error: None,
            recording: None,
            shortcut_note: None,
            snippets: Snippets::default(),
            snippet_name: make("Disk usage", cx),
            snippet_command: make("df -h", cx),
            editing: None,
            folder_menu: None,
            cli_command: None,
        };
        this.load_inputs(cx);
        this.set_integration(Integration::FolderMenu, None, cx);
        this.set_integration(Integration::CliCommand, None, cx);
        cx.subscribe(&this.blur, |t, _, ev: &SliderEvent, cx| match *ev {
            SliderEvent::Moved(v) => {
                set_blur_amount(v);
                cx.refresh_windows();
            }
            SliderEvent::Released(v) => t.apply(cx, move |s| s.blur_amount = Some(v)),
        })
        .detach();
        cx.subscribe(&this.tint_amount, |t, _, ev: &SliderEvent, cx| match *ev {
            SliderEvent::Moved(v) => {
                set_blur_tint_amount(v);
                cx.refresh_windows();
            }
            SliderEvent::Released(v) => t.apply(cx, move |s| s.blur_tint_amount = Some(v)),
        })
        .detach();
        for picker in [&this.accent, &this.tint] {
            cx.subscribe(picker, |t, _, ev: &AccentEvent, cx| {
                match ev {
                    AccentEvent::Changed => cx.emit(SettingsEvent::Changed),
                    AccentEvent::Failed(e) => t.error = Some(e.clone()),
                }
                cx.notify();
            })
            .detach();
        }
        this.load_snippets();
        cx.subscribe(&this.shortcut_search, |_, _, _: &InputEvent, cx| {
            cx.notify()
        })
        .detach();
        for input in [
            &this.ui_font,
            &this.terminal_font,
            &this.extra_mask,
            &this.patterns,
            &this.editor,
            &this.agent_socket,
        ] {
            cx.subscribe(input, |t, _, _: &InputEvent, cx| t.sync_inputs(cx))
                .detach();
        }
        this
    }

    /// Fill the text fields from the current settings.
    pub fn load_inputs(&self, cx: &mut Context<Self>) {
        let s = prefs::get();
        for (input, value) in [
            (&self.ui_font, s.ui_font.as_deref().unwrap_or_default()),
            (
                &self.terminal_font,
                s.terminal_font.as_deref().unwrap_or_default(),
            ),
            (&self.extra_mask, &s.extra_mask().join(", ")),
            (&self.patterns, &s.secret_file_patterns().join(", ")),
            (&self.editor, &s.editor_app()),
            (&self.agent_socket, &s.agent_socket()),
        ] {
            input.update(cx, |i, _| i.set_value(value));
        }
        self.accent.update(cx, |p, cx| p.load(cx));
        self.tint.update(cx, |p, cx| p.load(cx));
        self.blur.update(cx, |b, _| b.set_value(s.blur_amount()));
        self.tint_amount
            .update(cx, |b, _| b.set_value(s.blur_tint_amount()));
    }

    fn sync_inputs(&mut self, cx: &mut Context<Self>) {
        let ui = self.ui_font.read(cx).value().trim().to_string();
        let term = self.terminal_font.read(cx).value().trim().to_string();
        let extra = split_list(self.extra_mask.read(cx).value());
        let pats = split_list(self.patterns.read(cx).value());
        let typed = self.editor.read(cx).value().trim().to_string();
        let editor = unquote(&typed).to_string();
        if editor != typed {
            self.editor.update(cx, |i, _| i.set_value(&editor));
        }
        let socket = self.agent_socket.read(cx).value().trim().to_string();
        self.apply(cx, move |s| {
            s.ui_font = (!ui.is_empty()).then_some(ui);
            s.terminal_font = (!term.is_empty()).then_some(term);
            s.extra_mask = Some(extra);
            s.secret_file_patterns = Some(pats);
            s.editor_app = Some(editor);
            s.agent_socket = Some(socket);
        });
    }

    fn apply(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Settings)) {
        self.error = prefs::update(f)
            .err()
            .map(|e| format!("Could not save settings: {e}").into());
        cx.emit(SettingsEvent::Changed);
        cx.notify();
    }

    fn row(label: &str, desc: &str, control: impl IntoElement) -> gpui::Div {
        // The control moves below the text when both don't fit on one line.
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x_4()
            .gap_y_1()
            .py(px(4.))
            .border_b_1()
            .border_color(c(palette().border_variant))
            .child(
                div()
                    .flex_1()
                    .min_w(px(180.))
                    .child(div().child(label.to_string()))
                    .child(
                        div()
                            .text_xs()
                            .text_color(c(palette().placeholder))
                            .child(desc.to_string()),
                    ),
            )
            .child(div().flex_none().max_w_full().child(control))
    }

    /// Small heading over a run of related rows.
    fn group(name: &str) -> gpui::Div {
        div()
            .mt_4()
            .mb_1()
            .text_xs()
            .text_color(c(palette().muted))
            .child(name.to_uppercase())
    }

    fn title(title: &str) -> gpui::Div {
        div()
            .mt_4()
            .mb_1()
            .pb(px(6.))
            .border_b_2()
            .border_color(c(palette().border))
            .text_lg()
            .font_weight(FontWeight::SEMIBOLD)
            .child(title.to_string())
    }

    fn toggle(
        id: &'static str,
        label: &str,
        desc: &str,
        on: bool,
        set: fn(&mut Settings, bool),
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        Self::row(
            label,
            desc,
            checkbox(id, on, "").on_click(cx.listener(move |t, _: &ClickEvent, _, cx| {
                t.apply(cx, move |s| set(s, !on));
            })),
        )
    }

    fn set_integration(&mut self, which: Integration, on: Option<bool>, cx: &mut Context<Self>) {
        let task = cx.background_spawn(async move {
            let set = on.map_or(Ok(()), |on| which.set(on));
            (set, which.state())
        });
        cx.spawn(async move |this, cx| {
            let (set, state) = task.await;
            this.update(cx, |t, cx| {
                match which {
                    Integration::FolderMenu => t.folder_menu = state,
                    Integration::CliCommand => t.cli_command = state,
                }
                if let Err(e) = set {
                    t.error = Some(format!("{}: {e}", which.name()).into());
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn stepper(
        id: &'static str,
        label: &str,
        desc: &str,
        value: u32,
        (min, max, step, unit): (u32, u32, u32, &str),
        set: fn(&mut Settings, u32),
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let dec = value.saturating_sub(step).max(min);
        let inc = (value + step).min(max);
        let text = if value == 0 {
            "Off".to_string()
        } else if unit.is_empty() {
            value.to_string()
        } else {
            format!("{value} {unit}")
        };
        Self::row(
            label,
            desc,
            Self::number_control(id, text, dec, inc, set, cx),
        )
    }

    fn number_control(
        id: &'static str,
        text: String,
        dec: u32,
        inc: u32,
        set: fn(&mut Settings, u32),
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let adjust = |index: usize, icon, hint, value| {
            icon_button((id, index), icon, hint, palette().muted)
                .on_click(cx.listener(move |t, _, _, cx| t.apply(cx, move |s| set(s, value))))
        };
        div()
            .flex()
            .items_center()
            .gap_1()
            .child(adjust(0, "minus", "Decrease", dec))
            .child(div().w(px(96.)).flex().justify_center().child(text))
            .child(adjust(1, "plus", "Increase", inc))
    }

    fn zoom_row(&self, s: &Settings, cx: &mut Context<Self>) -> gpui::Div {
        let size = s.terminal_font_size();
        let (dec, inc) = (zoomed(size, -1.), zoomed(size, 1.));
        Self::row(
            "Zoom",
            &format!("Size of the terminal text. {}", crate::platform::ZOOM_KEYS),
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    icon_button("t-zoom-reset", "refresh", "Reset zoom", palette().muted)
                        .when(s.terminal_font_size.is_none(), Styled::invisible)
                        .on_click(
                            cx.listener(|t, _, _, cx| t.apply(cx, |s| s.terminal_font_size = None)),
                        ),
                )
                .child(
                    icon_button(("t-zoom", 0usize), "minus", "Zoom out", palette().muted).on_click(
                        cx.listener(move |t, _, _, cx| {
                            t.apply(cx, move |s| s.terminal_font_size = Some(dec))
                        }),
                    ),
                )
                .child(
                    div()
                        .w(px(110.))
                        .flex()
                        .justify_center()
                        .child(format!("{}% ({size} pt)", zoom_percent(size))),
                )
                .child(
                    icon_button(("t-zoom", 1usize), "plus", "Zoom in", palette().muted).on_click(
                        cx.listener(move |t, _, _, cx| {
                            t.apply(cx, move |s| s.terminal_font_size = Some(inc))
                        }),
                    ),
                ),
        )
    }

    fn transfer_limit(value: u32, cx: &mut Context<Self>) -> gpui::Div {
        const LIMITS: [u32; 11] = [
            0, 128, 256, 512, 1024, 2048, 5120, 10240, 25600, 51200, 102400,
        ];
        let dec = LIMITS.into_iter().rev().find(|&v| v < value).unwrap_or(0);
        let inc = LIMITS
            .into_iter()
            .find(|&v| v > value)
            .unwrap_or(LIMITS[LIMITS.len() - 1]);
        let text = match value {
            0 => "Off".to_string(),
            v if v < 1024 => format!("{v} KB/s"),
            v => format!("{} MB/s", v / 1024),
        };
        Self::number_control(
            "f-limit",
            text,
            dec,
            inc,
            |s, v| s.transfer_limit_kbps = Some(v),
            cx,
        )
    }

    fn editor_field(&self, cx: &mut Context<Self>) -> gpui::Div {
        Self::row(
            "Editor for server files",
            crate::platform::EDITOR_HINT,
            div()
                .w(px(320.))
                .flex()
                .gap_1()
                .child(div().flex_1().min_w_0().child(self.editor.clone()))
                .child(
                    button("ed-browse", "Browse")
                        .flex_shrink_0()
                        .on_click(cx.listener(|t, _, _, cx| t.browse_editor(cx))),
                ),
        )
    }

    fn browse_editor(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose editor".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(p) = paths.first()
            {
                let path = p.to_string_lossy().into_owned();
                this.update(cx, |t, cx| {
                    t.editor.update(cx, |i, _| i.set_value(&path));
                    t.sync_inputs(cx);
                })
                .ok();
            }
        })
        .detach();
    }

    /// Quick picks for the editor field: the system default plus installed known editors.
    fn editor_picks(&self, current: &str, cx: &mut Context<Self>) -> gpui::Div {
        let pick = |t: &mut Self, name: String, cx: &mut Context<Self>| {
            t.editor.update(cx, |i, _| i.set_value(&name));
            t.sync_inputs(cx);
        };
        let mut chips = div().flex().flex_wrap().gap_1().child(
            if current.is_empty() {
                primary_button("ed-default", "System default")
            } else {
                button("ed-default", "System default")
            }
            .on_click(cx.listener(move |t, _, _, cx| pick(t, String::new(), cx))),
        );
        for (i, name) in self.editors.iter().enumerate() {
            let b = if *name == current {
                primary_button(("ed", i), name)
            } else {
                button(("ed", i), name)
            };
            let name = name.to_string();
            chips =
                chips.child(b.on_click(cx.listener(move |t, _, _, cx| pick(t, name.clone(), cx))));
        }
        div()
            .py(px(4.))
            .border_b_1()
            .border_color(c(palette().border_variant))
            .child(chips)
    }

    /// Keychain or encrypted file, plus lock state and master password for the file.
    fn credentials(&self, cx: &mut Context<Self>) -> gpui::Div {
        let store = secrets::store();
        let mut picks = div().flex().gap_1();
        for (i, &s) in secrets::STORES.iter().enumerate() {
            picks = picks.child(if store == s {
                primary_button(("s-store", i), s.name())
            } else {
                button(("s-store", i), s.name()).on_click(
                    cx.listener(move |_, _, _, cx| cx.emit(SettingsEvent::SwitchStore(s))),
                )
            });
        }
        let mut d = div().flex().flex_col().child(if secrets::STORES.len() > 1 {
            Self::row(
                "Store passwords in",
                "Keychain uses macOS. Encrypted file keeps them in secrets.toml, sealed with AES-256 under a key from your master password (Argon2id). Switching moves every saved secret across.",
                picks,
            )
        } else {
            Self::row(
                "Passwords",
                "Kept in secrets.toml, sealed with AES-256 under a key from your master password (Argon2id).",
                div(),
            )
        });
        if store == Store::File {
            let unlocked = secrets::is_unlocked();
            let mut controls = div().flex().gap_1();
            if unlocked {
                controls =
                    controls
                        .child(button("s-change", "Change password").on_click(
                            cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::ChangeMaster)),
                        ))
                        .child(
                            button("s-lock", "Lock now")
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::Lock))),
                        );
            } else {
                controls = controls.child(
                    primary_button("s-unlock", "Unlock")
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::Unlock))),
                );
            }
            d = d.child(Self::row(
                if unlocked {
                    "Secrets file is unlocked"
                } else {
                    "Secrets file is locked"
                },
                "Unlocked until Wiz quits or you lock it. Connecting while locked asks for the master password.",
                controls,
            ));
        }
        d = d.child(Self::row(
            "Import hosts",
            "From your SSH config, MobaXterm, a PuTTY registry export or a CSV file. You pick which hosts to add.",
            button("s-import", "Import")
                .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::Import))),
        ));
        d = d.child(Self::toggle(
            "s-key-hint",
            "Key type tip",
            "In the host form, mention that OpenSSH now makes ECDSA P-384 keys when an \
             Ed25519 key is picked.",
            prefs::get().key_type_hint(),
            |s, v| s.key_type_hint = Some(v),
            cx,
        ));
        if !crate::platform::LOCAL_SHELL {
            return d;
        }
        let socket = self.agent_socket.read(cx).value().trim();
        let offer = self.onepassword.filter(|p| *p != socket);
        d.child(Self::row(
            "SSH agent",
            crate::platform::AGENT_HINT,
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().w(px(320.)).child(self.agent_socket.clone()))
                .when_some(offer, |d, p| {
                    d.child(
                        button("s-1password", "Use 1Password")
                            .on_click(cx.listener(move |t, _, _, cx| t.use_agent(p, cx))),
                    )
                }),
        ))
    }

    fn use_agent(&mut self, socket: &str, cx: &mut Context<Self>) {
        self.agent_socket.update(cx, |i, _| i.set_value(socket));
        self.sync_inputs(cx);
    }

    fn text(&self, label: &str, desc: &str, input: &Entity<TextInput>) -> gpui::Div {
        Self::row(label, desc, div().w(px(320.)).child(input.clone()))
    }
}

impl Focusable for SettingsView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let compact = crate::widgets::compact(window.viewport_size().width);
        div()
            .id("settings-page")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|_, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    cx.emit(SettingsEvent::Close);
                    cx.stop_propagation();
                }
            }))
            .size_full()
            .flex()
            .when(!compact || !self.picked, |d| d.child(self.nav(compact, cx)))
            .when(!compact || self.picked, |d| {
                d.child(
                    div()
                        .id("settings-content")
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .overflow_y_scroll()
                        .child(
                            div()
                                .max_w(px(780.))
                                .px_4()
                                .pb_4()
                                .flex()
                                .flex_col()
                                .when(compact, |d| {
                                    d.child(
                                        div().pt_2().child(
                                            nav::action(
                                                "settings-back",
                                                "arrow-left",
                                                "Settings",
                                                palette().muted,
                                            )
                                            .on_click(cx.listener(|t, _, _, cx| t.back(cx))),
                                        ),
                                    )
                                })
                                .child(Self::title(self.category.name()))
                                .child(self.page(cx))
                                .when_some(self.error.clone(), |d, e| {
                                    d.child(div().mt_2().text_color(c(palette().red)).child(e))
                                }),
                        ),
                )
            })
    }
}
