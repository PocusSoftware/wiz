use gpui::{Anchor, Point, point};

use super::*;
use crate::widgets::menu_row;

fn out_of_view(offset: f32, max: f32) -> (bool, bool) {
    (offset < -0.5, -offset < max - 0.5)
}

impl Workspace {
    pub(super) fn tabs_out_of_view(&self, window_w: Pixels) -> (bool, bool) {
        if !self.tab_width(window_w).1 {
            return (false, false);
        }
        out_of_view(
            self.tab_scroll.offset().x.into(),
            self.tab_scroll.max_offset().x.into(),
        )
    }

    pub(super) fn open_tab_list(
        &mut self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tab_list = Some(point(at.x, px(TITLEBAR_H)));
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn tab_list_view(&self, at: Point<Pixels>, cx: &mut Context<Self>) -> AnyElement {
        let items: Vec<_> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(ix, tab)| {
                let active = self.page == Page::Tab && ix == self.active;
                let group = tab
                    .group
                    .and_then(|g| self.group(g))
                    .map(|g| privacy::redact(&g.name).into_owned())
                    .unwrap_or_default();
                menu_row(
                    ("tl-tab", ix),
                    Self::tab_icon(&tab.kind),
                    Self::tab_text(tab, cx),
                    group,
                )
                .when(active, |d| d.text_color(c(accent_text())))
                .on_click(cx.listener(move |t, _, w, cx| {
                    t.tab_list = None;
                    t.select_tab(ix, w, cx);
                }))
            })
            .collect();
        self.menu_overlay(usize::MAX - 2, at, Anchor::TopRight, 280., items, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges_with_tabs_out_of_view() {
        assert_eq!(out_of_view(0., 0.), (false, false));
        assert_eq!(out_of_view(0., 300.), (false, true));
        assert_eq!(out_of_view(-120., 300.), (true, true));
        assert_eq!(out_of_view(-300., 300.), (true, false));
    }
}
