//! Terminal layouts and encrypted restart snapshots, plus the window's closed tabs.

use wiz_core::restore::{self as saved, Snapshot};

use super::*;

pub(super) enum Closed {
    Terminal(saved::Tab),
    Remote(String, Open),
    LocalDocker,
}

impl Tab {
    fn snapshot(&self, cx: &App, keep: impl Fn(&str) -> bool) -> Option<saved::Tab> {
        let panes: Vec<_> = self
            .panes
            .iter()
            .filter_map(PaneView::shell)
            .filter(|p| keep(&p.account))
            .map(|p| {
                let v = p.view.read(cx);
                saved::Pane {
                    account: p.account.clone(),
                    command: v.command.clone(),
                    content: v.content(),
                }
            })
            .collect();
        if panes.is_empty() {
            return None;
        }
        let layout = (panes.len() == self.panes.len() && panes.len() > 1).then(|| saved::Layout {
            columns: self.layout.clone(),
            widths: self.cols.iter().map(|s| s.target).collect(),
            heights: self
                .rows
                .iter()
                .map(|col| col.iter().map(|s| s.target).collect())
                .collect(),
            focused: self.focused,
        });
        Some(saved::Tab {
            label: self.label.to_string(),
            name: self.name.as_ref().map(ToString::to_string),
            pinned: self.pinned,
            group: None,
            panes,
            layout,
        })
    }

    fn restore_layout(&mut self, layout: saved::Layout) {
        let saved::Layout {
            columns,
            widths,
            heights,
            focused,
        } = layout;
        let valid = |shares: &[f32], n| {
            shares.len() == n
                && shares.iter().all(|&x| x > 0.)
                && (shares.iter().sum::<f32>() - 1.).abs() < 0.001
        };
        if !split::holds(&columns, self.panes.len())
            || !valid(&widths, columns.len())
            || heights.len() != columns.len()
            || !heights
                .iter()
                .zip(&columns)
                .all(|(sizes, col)| valid(sizes, col.len()))
        {
            return;
        }
        self.focused = focused.min(self.panes.len() - 1);
        self.manual = Some(columns.clone());
        self.layout = columns;
        self.cols = widths.into_iter().map(Spring::new).collect();
        self.rows = heights
            .into_iter()
            .map(|col| col.into_iter().map(Spring::new).collect())
            .collect();
    }
}

impl Workspace {
    pub(super) fn snapshot(&self, cx: &App) -> Snapshot {
        let mut snapshot = Snapshot::default();
        let mut groups = Vec::new();
        for (i, tab) in self.tabs.iter().enumerate() {
            let Some(mut saved) = tab.snapshot(cx, |a| a.is_empty() || self.cfg.host(a).is_some())
            else {
                continue;
            };
            if i == self.active {
                snapshot.active = snapshot.tabs.len();
            }
            saved.group = tab.group.and_then(|id| {
                let g = self.group(id)?;
                if let Some(at) = groups.iter().position(|&s| s == id) {
                    return Some(at);
                }
                let at = groups.len();
                groups.push(id);
                snapshot.groups.push(saved::Group {
                    name: g.name.to_string(),
                    color: g.color,
                    collapsed: g.collapsed,
                });
                Some(at)
            });
            snapshot.tabs.push(saved);
        }
        snapshot
    }

    pub(super) fn finish_quit(&self, cx: &mut Context<Self>) {
        if crate::prefs::get().restore_sessions() {
            self.save_and_quit(cx);
        } else {
            cx.quit();
        }
    }

    pub(super) fn save_and_quit(&self, cx: &mut Context<Self>) {
        let HostsState::Ready(key) = &self.hosts_state else {
            cx.quit();
            return;
        };
        let mut snapshot = self.snapshot(cx);
        for window in self.other_windows(cx) {
            if let Ok(other) = window.read(cx) {
                let mut extra = other.snapshot(cx);
                let offset = snapshot.groups.len();
                for tab in &mut extra.tabs {
                    tab.group = tab.group.map(|i| i + offset);
                }
                snapshot.tabs.extend(extra.tabs);
                snapshot.groups.extend(extra.groups);
            }
        }
        if snapshot.tabs.is_empty() {
            cx.quit();
            return;
        }
        let key = key.clone();
        let task = cx.background_spawn(async move { saved::save(&snapshot, &key) });
        cx.spawn(async move |this, cx| match task.await {
            Ok(()) => cx.update(|cx| cx.quit()),
            Err(e) => {
                this.update(cx, |t, cx| {
                    t.overlay = None;
                    t.set_status(
                        format!("Could not restore terminals on next launch: {e}"),
                        true,
                    );
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    pub(super) fn remember_tab(&mut self, tab: &Tab, cx: &App) {
        let closed = match tab.single_view() {
            None => {
                let Some(saved) = tab.snapshot(cx, |_| true) else {
                    return;
                };
                Closed::Terminal(saved)
            }
            Some(kind) => match (kind, tab.panes[0].account()) {
                (ViewKind::Docker(_), None) => Closed::LocalDocker,
                (ViewKind::Docker(_), Some(a)) => Closed::Remote(a.into(), Open::Docker),
                (ViewKind::Sftp(_), Some(a)) => Closed::Remote(a.into(), Open::Sftp),
                (ViewKind::Desktop(_), Some(a)) => Closed::Remote(a.into(), Open::Desktop),
                _ => return,
            },
        };
        self.closed.push_front(closed);
        self.closed.truncate(10);
    }

    pub(super) fn reopen_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal_open() {
            return;
        }
        match self.closed.pop_front() {
            Some(Closed::Terminal(tab)) => self.restore_saved(
                Snapshot {
                    tabs: vec![tab],
                    ..Snapshot::default()
                },
                window,
                cx,
            ),
            Some(Closed::LocalDocker) => self.open_local_docker(None, window, cx),
            Some(Closed::Remote(account, what)) => {
                if let Some(ix) = self.cfg.host_index(&account) {
                    self.open_host(ix, what, window, cx);
                } else if let Some((host, creds)) = self.quick.get(&account).cloned() {
                    self.connect(host, Some(creds), what, window, cx);
                } else {
                    self.set_status("The host was removed.", true);
                    cx.notify();
                }
            }
            None => {
                self.set_status("No closed tabs to reopen.", false);
                cx.notify();
            }
        }
    }

    pub(super) fn restore_saved(
        &mut self,
        snapshot: Snapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut views = Vec::new();
        let groups: Vec<u64> = snapshot
            .groups
            .into_iter()
            .map(|g| {
                let id = self.allocate_id();
                self.groups.push(TabGroup {
                    id,
                    name: g.name.into(),
                    color: g.color.min(crate::widgets::TAB_COLORS.len() - 1),
                    collapsed: g.collapsed,
                });
                id
            })
            .collect();
        let mut selected = None;
        for (i, tab) in snapshot
            .tabs
            .into_iter()
            .enumerate()
            .filter(|(_, t)| !t.panes.is_empty())
        {
            let panes = tab
                .panes
                .into_iter()
                .map(|p| {
                    let view = cx.new(|cx| TerminalView::restored(&p.content, p.command, cx));
                    self.watch_terminal(&view, window, cx);
                    views.push(view.downgrade());
                    PaneView::Shell(Pane {
                        view,
                        conn: None,
                        account: p.account,
                        password: None,
                    })
                })
                .collect();
            let mut t = self.new_tab(tab.label.into(), panes, cx);
            if let Some(layout) = tab.layout {
                t.restore_layout(layout);
            }
            t.pinned = tab.pinned;
            t.group = tab
                .group
                .and_then(|g| groups.get(g).copied())
                .filter(|_| !t.pinned);
            t.name = tab.name.map(Into::into);
            if i == snapshot.active || selected.is_none() {
                selected = Some(t.id);
            }
            self.tabs.push(t);
        }
        self.tabs.sort_by_key(|t| !t.pinned);
        self.prune_groups();
        if let Some(ix) = selected.and_then(|id| self.tab_index(id)) {
            self.select_tab(ix, window, cx);
        }
        for view in views {
            self.try_reattach(view, 0, true, window, cx);
        }
    }
}
