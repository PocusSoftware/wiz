//! The tab strip (also the title bar), opening, selecting and closing tabs, and quitting.

use gpui::WindowControlArea::{self, Close, Max, Min};
use gpui::{KeyDownEvent, MouseButton, MouseDownEvent, point};
use wiz_core::config::WindowControls;

use super::tab_menu::DraggedTab;
use super::*;

/// Width of the hosts tab at the start of the strip.
const HOME_W: f32 = 38.;
const NEW_TAB_W: f32 = 28.;
const PIN_W: f32 = 40.;
const TAB_MAX_W: f32 = home::LIST_W - HOME_W;

impl Workspace {
    pub(super) fn push_tab(
        &mut self,
        label: String,
        kind: TabKind,
        account: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab = self.new_tab(label, kind, account, cx);
        self.tabs.push(tab);
        self.select_tab(self.tabs.len() - 1, window, cx);
    }

    pub(super) fn new_tab(
        &mut self,
        label: String,
        kind: TabKind,
        account: Option<String>,
        cx: &mut Context<Self>,
    ) -> Tab {
        let id = self.next_tab;
        self.next_tab += 1;
        Tab {
            id,
            label: label.into(),
            kind,
            pinned: false,
            name: None,
            focus: cx.focus_handle(),
            account,
            group: None,
        }
    }

    pub(super) fn select_tab(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix >= self.tabs.len() {
            return;
        }
        // Re-selecting the current page only refocuses it; the enter animation is for changes.
        if self.page != Page::Tab || ix != self.active {
            self.epoch += 1;
        }
        self.active = ix;
        self.page = Page::Tab;
        self.expand_group_of(ix);
        self.tab_scroll.scroll_to_item(self.strip_item(ix));
        match &self.tabs[ix].kind {
            TabKind::Terminal(t) => {
                if let Some(p) = t.panes.get(t.focused).or(t.panes.first()) {
                    window.focus(&p.focus_handle(cx), cx)
                }
            }
            TabKind::Sftp(v) => {
                let h = v.read(cx).focus_handle(cx);
                window.focus(&h, cx)
            }
            TabKind::Logs(v) => {
                let h = v.read(cx).focus_handle(cx);
                window.focus(&h, cx)
            }
            TabKind::Desktop(v) => {
                let h = v.read(cx).focus_handle(cx);
                window.focus(&h, cx)
            }
            _ => window.focus(&self.focus, cx),
        }
        cx.notify();
    }

    /// Show the hosts or settings page.
    pub(super) fn show_page(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        if self.page != page {
            self.page = page;
            self.epoch += 1;
        }
        match (page, &self.settings) {
            (Page::Settings, Some(v)) => window.focus(&v.read(cx).focus_handle(cx), cx),
            // Typing on the hosts page searches.
            (Page::Home, _) => window.focus(&self.search.focus_handle(cx), cx),
            _ => window.focus(&self.focus, cx),
        }
        cx.notify();
    }

    pub(super) fn close_tab(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix >= self.tabs.len() {
            return;
        }
        // Dropping the view drops the shell input sender, which closes the channel.
        self.tabs.remove(ix);
        self.prune_groups();
        if self.page != Page::Tab {
            // Closed from the tab strip while another page shows: stay there.
            if ix < self.active || self.active >= self.tabs.len() {
                self.active = self.active.saturating_sub(1);
            }
            cx.notify();
        } else if self.tabs.is_empty() {
            self.active = 0;
            self.show_page(Page::Home, window, cx);
        } else {
            let next = if ix < self.active {
                self.active - 1
            } else {
                self.active
            };
            self.select_tab(next.min(self.tabs.len() - 1), window, cx);
        }
    }

    /// Close Tab: close the focused pane of a split, otherwise the whole tab.
    pub(super) fn close_current(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ix = self.active;
        let pane = match self.tabs.get(ix) {
            Some(Tab {
                kind: TabKind::Terminal(t),
                ..
            }) if t.panes.len() > 1 => Some(Self::focused_pane(t, window, cx)),
            _ => None,
        };
        self.request_close(ix, pane, window, cx);
    }

    /// Close a tab (or one pane of a split), first asking when the setting is on and it
    /// holds an SSH session.
    pub(super) fn request_close(
        &mut self,
        ix: usize,
        pane: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get(ix) else {
            return;
        };
        if Self::holds_session(tab, cx) && crate::prefs::get().confirm_close() {
            if self.overlay.is_some() {
                return;
            }
            self.overlay = Some(Overlay::ConfirmClose(tab.id, pane, false));
            // Take keyboard focus from the terminal so Enter and Esc reach the dialog.
            window.focus(&self.focus, cx);
            cx.notify();
            return;
        }
        self.do_close(ix, pane, window, cx);
    }

    /// Tabs on a server (terminal, files, remote Docker) hold an SSH session.
    pub(super) fn holds_session(tab: &Tab, cx: &App) -> bool {
        match &tab.kind {
            TabKind::Terminal(t) => t.panes.iter().any(|p| match p {
                PaneView::Shell(_) => true,
                PaneView::View(tab) => Self::holds_session(tab, cx),
            }),
            TabKind::Sftp(_) | TabKind::Desktop(_) => true,
            TabKind::Docker(v) => v.read(cx).is_remote(),
            TabKind::Logs(_) => false,
        }
    }

    /// Quit, unless the setting is on and sessions are still open.
    pub fn request_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.open_sessions(cx);
        if open > 0 && crate::prefs::get().block_quit() {
            self.quit_notice = Some(open);
            window.focus(&self.focus, cx);
            cx.notify();
        } else {
            cx.quit();
        }
    }

    /// Close every tab, which ends its sessions, then quit.
    pub(super) fn close_all_and_quit(&mut self, cx: &mut Context<Self>) {
        self.quit_notice = None;
        self.tabs.clear();
        self.active = 0;
        cx.quit();
    }

    pub(super) fn dismiss_quit_notice(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.quit_notice = None;
        if self.page == Page::Tab {
            self.select_tab(self.active, window, cx);
        } else {
            cx.notify();
        }
    }

    pub(super) fn do_close(
        &mut self,
        ix: usize,
        pane: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match pane {
            Some(p) => self.close_pane(ix, p, window, cx),
            None => self.close_tab(ix, window, cx),
        }
    }

    /// Answer the close dialog.
    pub(super) fn answer_close(&mut self, yes: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Overlay::ConfirmClose(id, pane, dont_ask)) = self.overlay else {
            return;
        };
        self.overlay = None;
        if yes && dont_ask {
            match crate::prefs::update(|s| s.confirm_close = Some(false)) {
                Ok(()) => self.set_status(
                    "Sessions now close without asking. Settings, Terminal and network turns it back on.",
                    false,
                ),
                Err(e) => self.set_status(format!("Could not save settings: {e}"), true),
            }
            self.settings_changed(cx);
        }
        let Some(ix) = self.tabs.iter().position(|t| t.id == id) else {
            cx.notify();
            return;
        };
        if yes {
            self.do_close(ix, pane, window, cx);
        } else if self.page == Page::Tab {
            self.select_tab(self.active, window, cx);
        } else {
            cx.notify();
        }
    }

    pub(super) fn tab_text(tab: &Tab, cx: &App) -> String {
        if let Some(name) = &tab.name {
            return privacy::redact(name).into_owned();
        }
        let text = privacy::redact(&tab.label).into_owned();
        if let TabKind::Terminal(t) = &tab.kind
            && let Some(p) = t.panes.get(t.focused).and_then(PaneView::shell)
            && let Some(title) = p.view.read(cx).title()
            && !title.is_empty()
        {
            return format!("{text} · {}", privacy::redact(&title));
        }
        text
    }

    pub(super) fn tab_icon(kind: &TabKind) -> &'static str {
        match kind {
            TabKind::Terminal(_) => "terminal",
            TabKind::Docker(_) => "container",
            TabKind::Desktop(_) => "monitor",
            TabKind::Sftp(_) => "folder",
            TabKind::Logs(_) => "logs",
        }
    }

    pub(super) fn tab_width(&self, window_w: Pixels) -> (f32, bool) {
        // Share the space between the hat and the buttons on the right: a tab is as wide
        // as the host list beside the hat (so the first one lines up with its edge) until
        // they don't fit, then they narrow down to 110 px and the strip scrolls.
        const RESERVED: f32 = HOME_W + 4. * 24. + 3. + 8. + 3. * 40. + 32.;
        let new_tab_w = if crate::prefs::get().show_new_tab_button() {
            NEW_TAB_W
        } else {
            0.
        };
        let pinned = self.tabs.iter().filter(|t| t.pinned).count();
        let wide = (0..self.tabs.len())
            .filter(|&ix| !self.tabs[ix].pinned && !self.tab_hidden(ix))
            .count();
        let headers: f32 = self.groups.iter().map(|g| self.header_w(g)).sum();
        let room = f32::from(window_w) - RESERVED - new_tab_w - pinned as f32 * PIN_W - headers;
        let squeezed = room / (wide.max(1) as f32) < 110.;
        let room = if squeezed { room - NEW_TAB_W } else { room };
        ((room / wide.max(1) as f32).clamp(110., TAB_MAX_W), squeezed)
    }

    pub(super) fn chromeless(&self) -> bool {
        self.page == Page::Tab && !self.tabs.is_empty() && crate::prefs::get().hide_chrome()
    }

    /// A remote desktop in a full screen window hides the tab bar too, so it fills the screen.
    pub(super) fn desktop_fills_screen(&self, window: &Window) -> bool {
        self.page == Page::Tab
            && window.is_fullscreen()
            && matches!(
                self.tabs.get(self.active).map(|t| &t.kind),
                Some(TabKind::Desktop(_))
            )
    }

    /// The tab strip doubles as the title bar: empty space drags the window.
    pub(super) fn tab_bar(&self, window_w: Pixels, cx: &mut Context<Self>) -> impl IntoElement {
        let prefs = crate::prefs::get();
        let show_new_tab = prefs.show_new_tab_button();
        let (tab_w, squeezed) = self.tab_width(window_w);
        let left = prefs.window_controls() == WindowControls::Left;
        let (hidden_left, hidden_right) = self.tabs_out_of_view(window_w);
        let mut items: Vec<AnyElement> = Vec::new();
        for (ix, tab) in self.tabs.iter().enumerate() {
            if let Some(g) = self.starts_group(ix).and_then(|g| self.group(g)) {
                items.push(self.group_header(g, cx).into_any_element());
            }
            if !self.tab_hidden(ix) {
                items.push(
                    self.tab_element(ix, tab, tab_w, left, cx)
                        .into_any_element(),
                );
            }
        }
        // Room for the window buttons, which `window_controls` draws above everything.
        let room = || div().flex_none().w(px(CONTROLS_W));
        let (lead, trail) = if left {
            (Some(room()), None)
        } else {
            (None, Some(room()))
        };
        div()
            .h(px(TITLEBAR_H))
            .flex_none()
            .flex()
            .bg(bg_fill())
            .border_b_1()
            .border_color(c(palette().border_variant))
            .children(lead)
            .child(
                div()
                    .id("home-tab")
                    .track_focus(&self.home_focus)
                    .focus(|s| s.bg(c(palette().active)))
                    .on_key_down(cx.listener(move |t, ev: &KeyDownEvent, w, cx| {
                        t.strip_key(0, point(px(0.), px(0.)), ev, w, cx)
                    }))
                    .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                    .flex_none()
                    .h_full()
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .border_x_1()
                    .border_color(c(palette().border_variant))
                    .relative()
                    .when(self.page == Page::Home, |d| {
                        d.child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left_0()
                                .right_0()
                                .h(px(2.))
                                .bg(c(accent())),
                        )
                    })
                    .hover(|s| s.bg(c(palette().panel)))
                    .tooltip(crate::widgets::tip("Hosts"))
                    .on_click(cx.listener(|t, _, w, cx| t.show_page(Page::Home, w, cx)))
                    .child(icon(
                        "hat",
                        16.,
                        if self.page == Page::Home {
                            accent_text()
                        } else {
                            palette().muted
                        },
                    )),
            )
            // Tabs shrink to a minimum width, then the strip scrolls sideways. It never
            // pushes the buttons on the right out of the window.
            .child(
                div()
                    .relative()
                    .flex()
                    .h_full()
                    .min_w_0()
                    .flex_shrink(1.)
                    .child(
                        div()
                            .id("tabs")
                            .flex()
                            .flex_1()
                            .h_full()
                            .min_w_0()
                            .overflow_x_scroll()
                            .track_scroll(&self.tab_scroll)
                            .children(items),
                    )
                    .when(hidden_left, |d| d.child(edge_fade(true)))
                    .when(hidden_right, |d| d.child(edge_fade(false))),
            )
            .when(squeezed, |d| {
                d.child(
                    div()
                        .flex_none()
                        .h_full()
                        .w(px(NEW_TAB_W))
                        .flex()
                        .items_center()
                        .justify_center()
                        .border_l_1()
                        .border_color(c(palette().border_variant))
                        .child(
                            icon_button(
                                "tab-list",
                                "chevron-down",
                                format!("All tabs ({})", self.tabs.len()),
                                if self.tab_list.is_some() {
                                    accent_text()
                                } else {
                                    palette().muted
                                },
                            )
                            .on_click(cx.listener(
                                |t, ev: &ClickEvent, w, cx| t.open_tab_list(ev.position(), w, cx),
                            )),
                        ),
                )
            })
            .children(show_new_tab.then(|| {
                div()
                    .flex_none()
                    .h_full()
                    .w(px(NEW_TAB_W))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        icon_button("new-tab", "plus", "New local terminal", palette().muted)
                            .on_click(
                                cx.listener(|t, _, w, cx| t.open_local_shell(None, None, w, cx)),
                            ),
                    )
            }))
            .child(crate::platform::title_bar(
                div().id("title-drag").flex_1().min_w(px(32.)).h_full(),
            ))
            .child(
                div()
                    .flex_none()
                    .h_full()
                    .px(px(4.))
                    .flex()
                    .items_center()
                    // Touching buttons share their edge pixel, and a click there hit both.
                    .gap(px(1.))
                    .children(self.titlebar_buttons(cx)),
            )
            .children(trail)
    }

    fn tab_element(
        &self,
        ix: usize,
        tab: &Tab,
        tab_w: f32,
        left: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let active = self.page == Page::Tab && ix == self.active;
        let text = Self::tab_text(tab, cx);
        let compact = tab.pinned && self.rename_field(tab.id).is_none();
        let panes = match &tab.kind {
            TabKind::Terminal(t) => t.panes.len(),
            _ => 1,
        };
        let id = tab.id;
        let strip_x = if left { CONTROLS_W } else { 0. } + HOME_W;
        let x = self
            .tab_scroll
            .bounds_for_item(self.strip_item(ix))
            .map_or(px(strip_x + ix as f32 * tab_w), |b| b.left());
        let menu_at = point(x + self.tab_scroll.offset().x, px(TITLEBAR_H));
        let group_color = tab
            .group
            .and_then(|g| self.group(g))
            .map(|g| tab_groups::COLORS[g.color]);
        div()
            .id(("tab", ix))
            .group(format!("tab-{ix}"))
            // Only the selected tab is a Tab stop; the arrow keys move along the strip.
            .track_focus(&tab.focus.clone().tab_stop(ix == self.active))
            .focus(|s| s.bg(c(palette().active)))
            .on_key_down(cx.listener(move |t, ev: &KeyDownEvent, w, cx| {
                t.strip_key(ix + 1, menu_at, ev, w, cx)
            }))
            .h_full()
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(6.))
            .cursor_pointer()
            .flex_shrink_0()
            .w(px(if compact { PIN_W } else { tab_w }))
            .when(compact, |d| {
                d.justify_center()
                    .tooltip(crate::widgets::tip(text.clone()))
            })
            .border_r_1()
            .border_color(c(palette().border_variant))
            .relative()
            .when_some(group_color, |d, color| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .h(px(2.))
                        .bg(c(color)),
                )
            })
            .when(active, |d| {
                d.child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .right_0()
                        .h(px(2.))
                        .bg(c(accent())),
                )
            })
            .bg(bg_fill())
            .text_color(c(if active {
                palette().text
            } else {
                palette().muted
            }))
            .hover(|s| s.text_color(c(palette().text)))
            // Selecting moves focus to the tab's content; no flash of the focus look.
            .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
            .on_click(cx.listener(move |t, _, w, cx| t.select_tab(ix, w, cx)))
            .on_drag(
                DraggedTab {
                    id,
                    label: tab.label.clone(),
                },
                |d, _, _, cx| cx.new(|_| d.clone()),
            )
            .drag_over::<DraggedTab>(|s, _, _, _| s.bg(c(palette().active)))
            .on_drop(cx.listener(move |t, d: &DraggedTab, _, cx| t.move_tab(d.id, ix, cx)))
            // Middle click closes, like browsers; pinned tabs close only from the menu.
            .when(!tab.pinned, |d| {
                d.on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |t, _, w, cx| t.request_close(ix, None, w, cx)),
                )
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |t, ev: &MouseDownEvent, w, cx| {
                    t.open_tab_menu(id, ev.position, w, cx)
                }),
            )
            .child(icon(
                Self::tab_icon(&tab.kind),
                13.,
                if active {
                    accent_text()
                } else {
                    palette().muted
                },
            ))
            .when(!compact, |d| {
                d.map(|d| match self.rename_field(id) {
                    Some(field) => d.child(field),
                    // Fills the tab, so the close button sits at its right edge.
                    None => d.child(div().flex_1().min_w_0().truncate().child(text)),
                })
                // Pane count of a split tab, outside the text so truncation never hides it.
                .when(panes > 1, |d| {
                    d.child(
                        div()
                            .flex_none()
                            .px(px(4.))
                            .rounded(px(2.))
                            .bg(c(palette().active))
                            .text_xs()
                            .text_color(c(palette().muted))
                            .child(panes.to_string()),
                    )
                })
            })
            .when(!tab.pinned, |d| {
                d.child(
                    icon_button(
                        ("tab-close", ix),
                        "x",
                        format!("Close ({})", crate::shortcuts::label("close_tab")),
                        palette().muted,
                    )
                    .size(px(16.))
                    // Delete on the focused tab does the same.
                    .tab_stop(false)
                    .on_click(cx.listener(move |t, _, w, cx| {
                        cx.stop_propagation();
                        t.request_close(ix, None, w, cx)
                    })),
                )
            })
    }

    /// The buttons at the right of the tab bar, in groups split by a thin line: the
    /// terminal in front, the whole window, then the app.
    fn titlebar_buttons(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let prefs = crate::prefs::get();
        let mut session: Vec<AnyElement> = self.latency_label().into_iter().collect();
        if prefs.show_split_button()
            && self.page == Page::Tab
            && matches!(
                self.tabs.get(self.active).map(|t| &t.kind),
                Some(TabKind::Terminal(_))
            )
        {
            session.push(
                icon_button(
                    "split-btn",
                    "columns",
                    format!(
                        "Split terminal ({} splits the same server, {} picks one)",
                        crate::shortcuts::label("split"),
                        crate::shortcuts::label("split_menu")
                    ),
                    palette().muted,
                )
                .on_click(cx.listener(|t, ev: &ClickEvent, w, cx| {
                    t.open_split_menu(Some(ev.position()), w, cx)
                }))
                .into_any_element(),
            );
        }
        if self.page == Page::Tab
            && matches!(
                self.tabs.get(self.active).map(|t| &t.kind),
                Some(TabKind::Desktop(_))
            )
        {
            session.push(
                icon_button(
                    "full-screen-btn",
                    "fullscreen",
                    format!(
                        "Full screen ({}, Esc twice to leave)",
                        crate::platform::format_keys(crate::platform::FULL_SCREEN_KEYS)
                    ),
                    palette().muted,
                )
                .debug_selector(|| "full-screen-btn".into())
                .on_click(cx.listener(|_, _, w, _| w.toggle_fullscreen()))
                .into_any_element(),
            );
        }
        let mut window = Vec::new();
        if prefs.show_quick_connect_button() {
            window.push(
                icon_button(
                    "quick-btn",
                    "zap",
                    format!(
                        "Quick connect ({})",
                        crate::shortcuts::label("quick_connect")
                    ),
                    palette().muted,
                )
                .on_click(cx.listener(|t, _, w, cx| t.open_quick(w, cx)))
                .into_any_element(),
            );
        }
        self.spots.set(welcome::Spots::default());
        if prefs.show_privacy_button() {
            window.push(
                welcome::track_spot(
                    icon_button(
                        "hide-btn",
                        if privacy::hide() { "eye-off" } else { "eye" },
                        "Hide sensitive information",
                        if privacy::hide() {
                            accent_text()
                        } else {
                            palette().muted
                        },
                    ),
                    &self.spots,
                    |s, b| s.eye = Some(b),
                )
                .on_click(cx.listener(|t, _, _, cx| t.toggle_hide(cx)))
                .into_any_element(),
            );
        }
        let mut app: Vec<AnyElement> = self
            .update_chip(cx)
            .map(IntoElement::into_any_element)
            .into_iter()
            .collect();
        app.push(
            welcome::track_spot(
                icon_button(
                    "help-btn",
                    "keyboard",
                    format!("Keyboard shortcuts ({})", crate::shortcuts::label("help")),
                    if matches!(self.overlay, Some(Overlay::Help)) {
                        accent_text()
                    } else {
                        palette().muted
                    },
                ),
                &self.spots,
                |s, b| s.keys = Some(b),
            )
            .on_click(cx.listener(|t, _, w, cx| t.toggle_help(w, cx)))
            .into_any_element(),
        );
        app.push(
            icon_button(
                "settings-btn",
                "sliders",
                if self.page == Page::Settings {
                    "Close settings (Esc)".to_string()
                } else {
                    format!("Settings ({})", crate::shortcuts::label("settings"))
                },
                if self.page == Page::Settings {
                    accent_text()
                } else {
                    palette().muted
                },
            )
            .on_click(cx.listener(|t, _, w, cx| t.toggle_settings(w, cx)))
            .into_any_element(),
        );
        let mut out = Vec::new();
        for group in [session, window, app] {
            if group.is_empty() {
                continue;
            }
            if !out.is_empty() {
                out.push(
                    div()
                        .w(px(1.))
                        .h(px(14.))
                        .mx(px(4.))
                        .bg(c(palette().border_variant))
                        .into_any_element(),
                );
            }
            out.extend(group);
        }
        out
    }

    /// The window buttons, at the end of the tab bar picked in settings. They sit above the
    /// dialogs, so the window can still be minimized or closed while one is open. On the
    /// left they go close first, like macOS; on the right close last, like Windows.
    pub(super) fn window_controls() -> impl IntoElement {
        let left = crate::prefs::get().window_controls() == WindowControls::Left;
        let min = win_button("win-min", "minus", palette().active, Min, |w, _| {
            w.minimize_window()
        });
        let max = win_button("win-max", "maximize", palette().active, Max, |w, _| {
            w.zoom_window()
        });
        // Closing the last window quits, so it goes through the same check.
        let close = win_button("win-close", "x", palette().red, Close, |w, cx| {
            if let Some(Some(root)) = w.root::<Workspace>() {
                root.update(cx, |r, cx| r.close_window(w, cx));
            }
        });
        div()
            .absolute()
            .top_0()
            .map(|d| if left { d.left_0() } else { d.right_0() })
            .w(px(CONTROLS_W))
            // Above the tab bar's bottom border, not over it.
            .h(px(TITLEBAR_H - 1.))
            .flex()
            .map(|d| if left { d.border_r_1() } else { d.border_l_1() })
            .border_color(c(palette().border_variant))
            .bg(bg_fill())
            // A click here is not a click outside an open dialog.
            .occlude()
            .children(if left {
                [close, min, max]
            } else {
                [min, max, close]
            })
    }

    /// The page under the tab bar. `width` is the window's, for the hosts page layout.
    pub(super) fn content(&self, width: Pixels, cx: &mut Context<Self>) -> AnyElement {
        match (self.page, &self.settings) {
            (Page::Settings, Some(v)) => return v.clone().into_any_element(),
            (Page::Tab, _) if !self.tabs.is_empty() => {}
            _ => return self.home_view(width, cx),
        }
        match self.tabs.get(self.active).map(|t| &t.kind) {
            Some(TabKind::Terminal(t)) if t.panes.len() == 1 => div()
                .size_full()
                .flex()
                .flex_col()
                .child(div().flex_1().min_h_0().child(t.panes[0].element()))
                .children(
                    t.panes[0]
                        .shell()
                        .and_then(|s| s.conn.as_ref())
                        .and_then(|c| self.pane_stats_bar(c, self.content_width())),
                )
                .into_any_element(),
            Some(TabKind::Terminal(t)) => self.split_view(t, cx),
            Some(TabKind::Docker(v)) => v.clone().into_any_element(),
            Some(TabKind::Desktop(v)) => v.clone().into_any_element(),
            Some(TabKind::Sftp(v)) => v.clone().into_any_element(),
            Some(TabKind::Logs(v)) => v.clone().into_any_element(),
            None => div()
                .size_full()
                .flex()
                .flex_col()
                .gap_2()
                .items_center()
                .justify_center()
                .text_color(c(palette().placeholder))
                .child(icon("terminal", 28., palette().active))
                .child("Pick a host to open a shell")
                .into_any_element(),
        }
    }
}

fn edge_fade(left: bool) -> Div {
    let solid = bg_fill();
    let clear = gpui::Hsla { a: 0., ..solid };
    let (from, to) = if left { (solid, clear) } else { (clear, solid) };
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .w(px(28.))
        .map(|d| if left { d.left_0() } else { d.right_0() })
        .bg(gpui::linear_gradient(
            90.,
            gpui::linear_color_stop(from, 0.),
            gpui::linear_color_stop(to, 1.),
        ))
}

/// Square, full-height window control for the custom title bar.
fn win_button(
    id: &'static str,
    name: &str,
    hover: u32,
    area: WindowControlArea,
    action: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let el = keyboard(div().id(id))
        .focus(move |s| s.bg(c(hover)))
        .w(px(40.))
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(move |s| s.bg(c(hover)))
        // The buttons touch: on their shared edge pixel only the top one takes the click.
        .occlude()
        .child(icon(name, 14., palette().text));
    crate::platform::window_button(el, area, action)
}
