use gpui::{Anchor, MouseButton, MouseDownEvent, Point};

use super::tab_menu::DraggedTab;
use super::*;
use crate::widgets::menu_row;

pub(super) const COLORS: [u32; 6] = [0x5b8def, 0x3fb67b, 0xe2b340, 0xe5604f, 0x9b7be8, 0x3cb8c4];
const COLOR_NAMES: [&str; 6] = ["blue", "green", "yellow", "red", "purple", "cyan"];

impl Workspace {
    pub(super) fn group(&self, id: u64) -> Option<&TabGroup> {
        self.groups.iter().find(|g| g.id == id)
    }

    fn group_label(g: &TabGroup) -> String {
        if g.name.is_empty() {
            format!("{} group", COLOR_NAMES[g.color])
        } else {
            privacy::redact(&g.name).into_owned()
        }
    }

    pub(super) fn starts_group(&self, ix: usize) -> Option<u64> {
        let g = self.tabs.get(ix)?.group?;
        (ix == 0 || self.tabs[ix - 1].group != Some(g)).then_some(g)
    }

    pub(super) fn tab_hidden(&self, ix: usize) -> bool {
        let active = self.page == Page::Tab && ix == self.active;
        !active
            && self
                .tabs
                .get(ix)
                .and_then(|t| t.group)
                .and_then(|g| self.group(g))
                .is_some_and(|g| g.collapsed)
    }

    pub(super) fn strip_item(&self, ix: usize) -> usize {
        let hidden = self.tab_hidden(ix);
        let mut at = ix.min(self.tabs.len());
        if hidden {
            while at > 0 && self.tabs[at - 1].group == self.tabs[at].group {
                at -= 1;
            }
        }
        let before: usize = (0..at)
            .map(|i| usize::from(self.starts_group(i).is_some()) + usize::from(!self.tab_hidden(i)))
            .sum();
        before + usize::from(!hidden && self.starts_group(at).is_some())
    }

    pub(super) fn header_w(&self, g: &TabGroup) -> f32 {
        if self.rename_field(g.id).is_some() {
            return 140.;
        }
        let name = if g.name.is_empty() {
            12.
        } else {
            (8. * g.name.chars().count() as f32).min(140.)
        };
        name + if g.collapsed { 40. } else { 24. }
    }

    pub(super) fn prune_groups(&mut self) {
        let tabs = &self.tabs;
        self.groups
            .retain(|g| tabs.iter().any(|t| t.group == Some(g.id)));
    }

    pub(super) fn expand_group_of(&mut self, ix: usize) {
        let Some(id) = self.tabs.get(ix).and_then(|t| t.group) else {
            return;
        };
        if let Some(g) = self.groups.iter_mut().find(|g| g.id == id) {
            g.collapsed = false;
        }
    }

    pub(super) fn set_tab_group(&mut self, id: u64, group: Option<u64>, cx: &mut Context<Self>) {
        let Some(ix) = self.tabs.iter().position(|t| t.id == id) else {
            return;
        };
        self.reorder(id, cx, |tab, others| {
            let old = tab.group;
            tab.group = group;
            tab.pinned = false;
            let after = |g| {
                others
                    .iter()
                    .rposition(|t| t.group == Some(g))
                    .map(|i| i + 1)
            };
            let pinned = others.iter().take_while(|t| t.pinned).count();
            group
                .and_then(after)
                .or_else(|| old.and_then(after))
                .unwrap_or(ix.max(pinned))
        });
    }

    pub(super) fn new_group(&mut self, tab: u64, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.next_tab;
        self.next_tab += 1;
        let color = (0..COLORS.len())
            .min_by_key(|&c| self.groups.iter().filter(|g| g.color == c).count())
            .unwrap_or_default();
        self.groups.push(TabGroup {
            id,
            name: SharedString::default(),
            color,
            collapsed: false,
        });
        self.set_tab_group(tab, Some(id), cx);
        self.start_rename(id, window, cx);
    }

    pub(super) fn toggle_group(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(g) = self.groups.iter_mut().find(|g| g.id == id) {
            g.collapsed = !g.collapsed;
        }
        self.tab_scroll.scroll_to_item(self.strip_item(self.active));
        cx.notify();
    }

    fn ungroup(&mut self, id: u64, cx: &mut Context<Self>) {
        for t in self.tabs.iter_mut().filter(|t| t.group == Some(id)) {
            t.group = None;
        }
        self.prune_groups();
        cx.notify();
    }

    fn set_group_color(&mut self, id: u64, color: usize, cx: &mut Context<Self>) {
        if let Some(g) = self.groups.iter_mut().find(|g| g.id == id) {
            g.color = color;
        }
        cx.notify();
    }

    pub(super) fn group_header(&self, g: &TabGroup, cx: &mut Context<Self>) -> Stateful<Div> {
        let id = g.id;
        let color = COLORS[g.color];
        let count = self.tabs.iter().filter(|t| t.group == Some(id)).count();
        let pill = div()
            .h(px(18.))
            .px(px(6.))
            .flex()
            .items_center()
            .gap(px(5.))
            .rounded(px(3.))
            .bg(with_alpha(color, 0.18))
            .text_xs()
            .text_color(c(color))
            .map(|d| match self.rename_field(id) {
                Some(field) => d.w(px(128.)).child(field),
                None if g.name.is_empty() => {
                    d.child(div().size(px(8.)).rounded_full().bg(c(color)))
                }
                None => d.child(
                    div()
                        .max_w(px(140.))
                        .truncate()
                        .child(privacy::redact(&g.name).into_owned()),
                ),
            })
            .when(g.collapsed, |d| {
                d.child(
                    div()
                        .px(px(4.))
                        .rounded(px(2.))
                        .bg(with_alpha(color, 0.25))
                        .child(count.to_string()),
                )
            });
        div()
            .id(("tab-group", id as usize))
            .flex_none()
            .w(px(self.header_w(g)))
            .overflow_hidden()
            .h_full()
            .px(px(6.))
            .flex()
            .items_center()
            .cursor_pointer()
            .border_r_1()
            .border_color(c(palette().border_variant))
            .relative()
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(2.))
                    .bg(c(color)),
            )
            .hover(|s| s.bg(c(palette().panel)))
            .tooltip(crate::widgets::tip(format!(
                "{} ({count} tabs)",
                if g.collapsed {
                    "Expand group"
                } else {
                    "Collapse group"
                }
            )))
            .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
            .on_click(cx.listener(move |t, _, _, cx| t.toggle_group(id, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |t, ev: &MouseDownEvent, w, cx| {
                    t.open_tab_menu(id, ev.position, w, cx)
                }),
            )
            .drag_over::<DraggedTab>(|s, _, _, _| s.bg(c(palette().active)))
            .on_drop(
                cx.listener(move |t, d: &DraggedTab, _, cx| t.set_tab_group(d.id, Some(id), cx)),
            )
            .child(pill)
    }

    pub(super) fn group_menu(
        &self,
        id: u64,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let g = self.group(id)?;
        let swatches = div()
            .h(px(28.))
            .px_2()
            .flex()
            .items_center()
            .gap(px(6.))
            .children(COLORS.iter().enumerate().map(|(i, &color)| {
                keyboard(div().id(("tg-color", i)))
                    .size(px(16.))
                    .rounded_full()
                    .cursor_pointer()
                    .bg(c(color))
                    .border_2()
                    .border_color(if i == g.color {
                        c(palette().text)
                    } else {
                        gpui::transparent_black()
                    })
                    .tooltip(crate::widgets::tip(COLOR_NAMES[i]))
                    .on_click(cx.listener(move |t, _, w, cx| {
                        t.set_group_color(id, i, cx);
                        t.close_tab_menu(w, cx);
                    }))
            }));
        let items = [
            menu_row("tg-rename", "pencil", "Rename group", "")
                .on_click(cx.listener(move |t, _, w, cx| {
                    t.tab_menu = None;
                    t.start_rename(id, w, cx);
                }))
                .into_any_element(),
            menu_row(
                "tg-fold",
                if g.collapsed {
                    "unfold-vertical"
                } else {
                    "fold-vertical"
                },
                if g.collapsed {
                    "Expand group"
                } else {
                    "Collapse group"
                },
                "",
            )
            .on_click(cx.listener(move |t, _, w, cx| {
                t.toggle_group(id, cx);
                t.close_tab_menu(w, cx);
            }))
            .into_any_element(),
            menu_row("tg-ungroup", "ungroup", "Ungroup", "")
                .on_click(cx.listener(move |t, _, w, cx| {
                    t.ungroup(id, cx);
                    t.close_tab_menu(w, cx);
                }))
                .into_any_element(),
            swatches.into_any_element(),
        ];
        Some(self.menu_overlay(id as usize, at, Anchor::TopLeft, 180., items, cx))
    }

    pub(super) fn group_items(&self, tab: &Tab, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        if tab.pinned {
            return Vec::new();
        }
        let id = tab.id;
        let mut items = vec![
            menu_row("tm-group-new", "group", "Add to new group", "").on_click(cx.listener(
                move |t, _, w, cx| {
                    t.tab_menu = None;
                    t.new_group(id, w, cx);
                },
            )),
        ];
        for g in self.groups.iter().filter(|g| tab.group != Some(g.id)) {
            let gid = g.id;
            items.push(
                menu_row(
                    ("tm-group", gid as usize),
                    "plus",
                    format!("Add to {}", Self::group_label(g)),
                    "",
                )
                .on_click(cx.listener(move |t, _, w, cx| {
                    t.set_tab_group(id, Some(gid), cx);
                    t.close_tab_menu(w, cx);
                })),
            );
        }
        if let Some(gid) = tab.group {
            items.push(
                menu_row("tm-group-remove", "minus", "Remove from group", "").on_click(
                    cx.listener(move |t, _, w, cx| {
                        t.set_tab_group(id, None, cx);
                        t.close_tab_menu(w, cx);
                    }),
                ),
            );
            items.push(
                menu_row("tm-group-rename", "pencil", "Rename group", "").on_click(cx.listener(
                    move |t, _, w, cx| {
                        t.tab_menu = None;
                        t.start_rename(gid, w, cx);
                    },
                )),
            );
            items.push(
                menu_row("tm-group-fold", "fold-vertical", "Collapse group", "").on_click(
                    cx.listener(move |t, _, w, cx| {
                        t.toggle_group(gid, cx);
                        t.close_tab_menu(w, cx);
                    }),
                ),
            );
            items.push(
                menu_row("tm-group-ungroup", "ungroup", "Ungroup", "").on_click(cx.listener(
                    move |t, _, w, cx| {
                        t.ungroup(gid, cx);
                        t.close_tab_menu(w, cx);
                    },
                )),
            );
        }
        items
    }
}
