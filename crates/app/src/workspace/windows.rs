//! More than one window: moving a tab into a window of its own or back, and closing or
//! quitting with sessions open in any of them.

use gpui::{Bounds, WindowBounds, WindowHandle, WindowOptions, size};

use super::*;

impl Workspace {
    pub(super) fn watch_terminal(
        &mut self,
        view: &Entity<TerminalView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.observe(view, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(
            view,
            window,
            |this, view, ev: &TerminalEvent, window, cx| {
                this.on_terminal_event(view.downgrade(), ev, window, cx)
            },
        )
        .detach();
    }

    pub(super) fn other_windows(&self, cx: &App) -> Vec<WindowHandle<Workspace>> {
        cx.windows()
            .into_iter()
            .filter(|w| w.window_id() != self.window.window_id())
            .filter_map(|w| w.downcast::<Workspace>())
            .collect()
    }

    pub(super) fn open_sessions(&self, cx: &Context<Self>) -> usize {
        let own = self
            .tabs
            .iter()
            .filter(|t| Self::holds_session(t, cx))
            .count();
        let others: usize = self
            .other_windows(cx)
            .iter()
            .filter_map(|w| w.read(cx).ok())
            .map(|w| w.tabs.iter().filter(|t| Self::holds_session(t, cx)).count())
            .sum();
        own + others
    }

    fn take_tab(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) -> Option<Moved> {
        let ix = self.tab_index(id)?;
        let tab = self.tabs.remove(ix);
        self.prune_groups();
        let accounts = tab.panes.iter().filter_map(PaneView::account);
        let live = accounts
            .clone()
            .filter_map(|a| Some((a.to_owned(), self.conns.get(a)?.clone())))
            .collect();
        let quick = accounts
            .filter_map(|a| Some((a.to_owned(), self.quick.get(a)?.clone())))
            .collect();
        if self.tabs.is_empty() && !self.other_windows(cx).is_empty() {
            window.remove_window();
        } else {
            self.active = self.active.min(self.tabs.len().saturating_sub(1));
            if self.tabs.is_empty() {
                self.show_page(Page::Home, window, cx);
            } else {
                self.select_tab(self.active, window, cx);
            }
        }
        Some(Moved { tab, live, quick })
    }

    fn adopt(&mut self, moved: Moved, window: &mut Window, cx: &mut Context<Self>) {
        let Moved {
            mut tab,
            live,
            quick,
        } = moved;
        for (account, l) in live {
            self.conns.entry(account).or_insert(l);
        }
        self.quick.extend(quick);
        for pane in tab.panes.iter().filter_map(PaneView::shell) {
            self.watch_terminal(&pane.view, window, cx);
        }
        tab.id = self.allocate_id();
        tab.group = None;
        self.tabs.push(tab);
        self.select_tab(self.tabs.len() - 1, window, cx);
        window.activate_window();
    }

    pub(super) fn pop_out(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(moved) = self.take_tab(id, window, cx) else {
            return;
        };
        let bounds = Bounds::centered(None, size(px(1000.), px(650.)), cx);
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..crate::platform::window_options()
            },
            |window, cx| {
                let workspace = cx.new(|cx| {
                    let mut w = Workspace::new(window, cx);
                    w.adopt(moved, window, cx);
                    w
                });
                crate::platform::on_window_open(window, &workspace, cx);
                workspace
            },
        );
        cx.spawn(async move |this, cx| {
            if let Err(e) = opened.await {
                this.update(cx, |this, cx| {
                    this.set_status(format!("Could not open a window: {e}"), true);
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    pub(super) fn move_to(
        &mut self,
        id: u64,
        to: WindowHandle<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(moved) = self.take_tab(id, window, cx) else {
            return;
        };
        to.update(cx, |w, window, cx| w.adopt(moved, window, cx))
            .ok();
    }

    pub fn should_close_window(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.other_windows(cx).is_empty() {
            self.request_quit(window, cx);
            false
        } else {
            true
        }
    }

    pub(super) fn close_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.should_close_window(window, cx) {
            window.remove_window();
        }
    }
}

struct Moved {
    tab: Tab,
    live: Vec<(String, Live)>,
    quick: Vec<(String, (Host, Credentials))>,
}
