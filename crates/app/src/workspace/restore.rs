//! Keeping open terminals across the restart of an update: their tabs, splits and content
//! are saved before quitting (`wiz_core::restore`), shown again on launch and reconnected.

use wiz_core::restore::{self as saved, Snapshot};

use super::*;

impl Workspace {
    /// Save the terminal tabs for the next launch. Quick connect panes are left out: their
    /// password is not kept, so they could not reconnect.
    pub(super) fn save_for_restart(&self, cx: &App) {
        let HostsState::Ready(key) = &self.hosts_state else {
            return;
        };
        let known = |a: &str| a.is_empty() || self.cfg.hosts.iter().any(|h| h.account() == a);
        let mut snapshot = Snapshot::default();
        let mut groups = Vec::new();
        for (i, tab) in self.tabs.iter().enumerate() {
            let TabKind::Terminal(t) = &tab.kind else {
                continue;
            };
            let panes: Vec<saved::Pane> = t
                .panes
                .iter()
                .filter_map(PaneView::shell)
                .filter(|p| known(&p.account))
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
                continue;
            }
            if i == self.active {
                snapshot.active = snapshot.tabs.len();
            }
            let group = tab.group.and_then(|id| {
                let g = self.group(id)?;
                let at = groups.iter().position(|&s| s == id).unwrap_or_else(|| {
                    groups.push(id);
                    snapshot.groups.push(saved::Group {
                        name: g.name.to_string(),
                        color: g.color,
                        collapsed: g.collapsed,
                    });
                    groups.len() - 1
                });
                Some(at)
            });
            snapshot.tabs.push(saved::Tab {
                label: tab.label.to_string(),
                name: tab.name.as_ref().map(ToString::to_string),
                pinned: tab.pinned,
                group,
                panes,
            });
        }
        if !snapshot.tabs.is_empty() {
            let _ = saved::save(&snapshot, key);
        }
    }

    /// Show the terminals saved before a restart, with their content, and reconnect each.
    pub(super) fn restore_saved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let HostsState::Ready(key) = &self.hosts_state else {
            return;
        };
        let Some(snapshot) = saved::take(key) else {
            return;
        };
        let mut views = Vec::new();
        let groups: Vec<u64> = snapshot
            .groups
            .into_iter()
            .map(|g| {
                let id = self.next_tab;
                self.next_tab += 1;
                self.groups.push(TabGroup {
                    id,
                    name: g.name.into(),
                    color: g.color.min(tab_groups::COLORS.len() - 1),
                    collapsed: g.collapsed,
                });
                id
            })
            .collect();
        for tab in snapshot.tabs {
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
            let mut t = self.new_tab(tab.label, TabKind::Terminal(TermTab::new(panes)), None, cx);
            t.pinned = tab.pinned;
            t.group = tab
                .group
                .and_then(|g| groups.get(g).copied())
                .filter(|_| !t.pinned);
            t.name = tab.name.map(Into::into);
            self.tabs.push(t);
        }
        self.prune_groups();
        if self.tabs.is_empty() {
            return;
        }
        self.select_tab(snapshot.active.min(self.tabs.len() - 1), window, cx);
        for view in views {
            self.try_reattach(view, 0, true, window, cx);
        }
    }
}
