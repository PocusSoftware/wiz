//! What a split tab holds: shells, plus files, Docker and logs views merged in from their tabs.

use super::*;

impl PaneView {
    pub(super) fn shell(&self) -> Option<&Pane> {
        match self {
            PaneView::Shell(p) => Some(p),
            PaneView::View(_) => None,
        }
    }

    pub(super) fn shell_mut(&mut self) -> Option<&mut Pane> {
        match self {
            PaneView::Shell(p) => Some(p),
            PaneView::View(_) => None,
        }
    }

    pub(super) fn view(&self) -> Option<&ViewPane> {
        match self {
            PaneView::Shell(_) => None,
            PaneView::View(t) => Some(t),
        }
    }

    pub(super) fn account(&self) -> Option<&str> {
        match self {
            PaneView::Shell(p) => Some(&p.account),
            PaneView::View(t) => t.account.as_deref(),
        }
    }

    pub(super) fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self {
            PaneView::Shell(p) => p.view.focus_handle(cx),
            PaneView::View(t) => match &t.kind {
                ViewKind::Sftp(v) => v.focus_handle(cx),
                ViewKind::Logs(v) => v.focus_handle(cx),
                ViewKind::Desktop(v) => v.focus_handle(cx),
                ViewKind::Docker(_) => t.focus.clone(),
            },
        }
    }

    pub(super) fn title(&self, cx: &App) -> String {
        match self {
            PaneView::Shell(p) => p
                .view
                .read(cx)
                .title()
                .filter(|t| !t.is_empty())
                .map_or_else(|| "shell".into(), |t| privacy::redact(&t).into_owned()),
            PaneView::View(t) => privacy::redact(&t.label).into_owned(),
        }
    }

    pub(super) fn element(&self) -> AnyElement {
        match self {
            PaneView::Shell(p) => p.view.clone().into_any_element(),
            PaneView::View(t) => match &t.kind {
                ViewKind::Docker(v) => div()
                    .size_full()
                    .track_focus(&t.focus)
                    .child(v.clone())
                    .into_any_element(),
                ViewKind::Desktop(v) => v.clone().into_any_element(),
                ViewKind::Sftp(v) => v.clone().into_any_element(),
                ViewKind::Logs(v) => v.clone().into_any_element(),
            },
        }
    }
}

impl Tab {
    pub(super) fn focused_shell(&self) -> Option<&Pane> {
        self.panes
            .get(self.focused)
            .and_then(PaneView::shell)
            .or_else(|| self.panes.iter().find_map(PaneView::shell))
    }

    pub(super) fn single_view(&self) -> Option<&ViewKind> {
        match self.panes.as_slice() {
            [PaneView::View(v)] => Some(&v.kind),
            _ => None,
        }
    }

    pub(super) fn icon(&self) -> &'static str {
        match self.single_view() {
            None => "terminal",
            Some(ViewKind::Docker(_)) => "container",
            Some(ViewKind::Desktop(_)) => "monitor",
            Some(ViewKind::Sftp(_)) => "folder",
            Some(ViewKind::Logs(_)) => "logs",
        }
    }
}
