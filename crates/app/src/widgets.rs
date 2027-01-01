//! Small building blocks shared by every view: buttons, icons, tooltips, checkboxes, plus
//! the text input and animations in the submodules.

pub mod accent;
pub mod anim;
pub mod input;
pub mod slider;
pub mod soft_keys;

use gpui::{
    Action, AnyView, App, Context, Div, ElementId, IntoElement, KeyDownEvent, MouseButton, Pixels,
    Render, SharedString, Stateful, Window, actions, div, prelude::*, px, svg,
};

use crate::theme::*;

// The arrow keys on a focused control, handled by the window (which keeps focus inside an
// open dialog).
actions!(widgets, [FocusNext, FocusPrev]);

pub const TAB_COLORS: [u32; 6] = [0x5b8def, 0x3fb67b, 0xe2b340, 0xe5604f, 0x9b7be8, 0x3cb8c4];
pub const COLOR_NAMES: [&str; 6] = ["blue", "green", "yellow", "red", "purple", "cyan"];

pub fn tab_swatch(id: impl Into<ElementId>, i: usize, selected: bool) -> Stateful<Div> {
    keyboard(div().id(id))
        .size(px(16.))
        .rounded_full()
        .cursor_pointer()
        .bg(c(TAB_COLORS[i]))
        .border_2()
        .border_color(if selected {
            c(palette().text)
        } else {
            gpui::transparent_black()
        })
        .tooltip(tip(COLOR_NAMES[i]))
}

struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .mt_1()
            .px_2()
            .py_1()
            .rounded(px(2.))
            .bg(c(palette().elevated))
            .border_1()
            .border_color(c(palette().border))
            .text_xs()
            .text_color(c(palette().text))
            .child(self.0.clone())
    }
}

pub fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |_, cx| cx.new(|_| Tip(text.clone())).into()
}

/// What follows the mouse while a tab or split pane is dragged.
pub fn drag_chip(label: SharedString) -> Div {
    div()
        .px_2()
        .py(px(3.))
        .rounded(px(2.))
        .bg(c(palette().elevated))
        .border_1()
        .border_color(c(palette().border))
        .text_color(c(palette().text))
        .font_family(ui())
        .text_size(px(12.))
        .child(label)
}

/// The text a key press types. gpui on Windows reports the space bar with none.
pub fn typed<'a>(key: &str, key_char: Option<&'a str>) -> Option<&'a str> {
    key_char.or((key == "space").then_some(" "))
}

/// Make a clickable element reachable with Tab and the arrow keys and pressable with Enter
/// or Space, with a ring while it has keyboard focus. Callers without a border override
/// `focus` with a background instead.
pub fn keyboard(el: Stateful<Div>) -> Stateful<Div> {
    el.tab_index(0)
        .focus(|s| s.border_color(c(palette().text)))
        // A mouse click leaves focus where it was (the terminal keeps typing), like macOS
        // buttons, and the ring shows only for the keyboard.
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        // gpui clicks on key up; stop the key down from also reaching the dialog's
        // Enter (submit) while Cancel has focus.
        .on_key_down(|ev: &KeyDownEvent, window, cx| {
            let k = &ev.keystroke;
            if k.modifiers.modified() {
                return;
            }
            match k.key.as_str() {
                "enter" | "space" => {}
                "left" | "up" => window.dispatch_action(FocusPrev.boxed_clone(), cx),
                "right" | "down" => window.dispatch_action(FocusNext.boxed_clone(), cx),
                _ => return,
            }
            cx.stop_propagation();
        })
}

pub fn icon(name: &str, size: f32, color: u32) -> gpui::Svg {
    svg()
        .path(format!("icons/{name}.svg"))
        .size(px(size))
        .flex_none()
        .text_color(c(icon_color(color)))
}

/// Square icon button with a hover tooltip.
pub fn icon_button(
    id: impl Into<ElementId>,
    name: &str,
    tooltip: impl Into<SharedString>,
    color: u32,
) -> Stateful<Div> {
    keyboard(div().id(id))
        .size(px(24.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(2.))
        // Room for the focus ring.
        .border_1()
        .border_color(gpui::transparent_black())
        .cursor_pointer()
        .hover(|s| s.bg(c(palette().hover)))
        .active(|s| s.bg(c(palette().active)))
        .tooltip(tip(tooltip))
        .child(icon(name, 13., color))
}

/// The frame of a menu `width` wide.
pub fn menu_panel(width: f32) -> Div {
    div()
        .w(px(width))
        .p_1()
        .flex()
        .flex_col()
        .rounded(px(8.))
        .bg(c(palette().elevated))
        .border_1()
        .border_color(c(palette().border))
        .shadow_lg()
        .text_color(c(palette().text))
}

/// A menu row: icon, text, and a muted note (its key shortcut) on the right.
pub fn menu_row(
    id: impl Into<ElementId>,
    icon_name: &str,
    text: impl Into<SharedString>,
    note: impl Into<SharedString>,
) -> Stateful<Div> {
    tinted_menu_row(id, icon_name, text, note, palette().text)
}

pub fn menu_danger_row(
    id: impl Into<ElementId>,
    icon_name: &str,
    text: impl Into<SharedString>,
    note: impl Into<SharedString>,
) -> Stateful<Div> {
    tinted_menu_row(id, icon_name, text, note, danger())
}

fn tinted_menu_row(
    id: impl Into<ElementId>,
    icon_name: &str,
    text: impl Into<SharedString>,
    note: impl Into<SharedString>,
    color: u32,
) -> Stateful<Div> {
    keyboard(div().id(id))
        .focus(|s| s.bg(c(palette().active)))
        .h(px(26.))
        .px_2()
        .flex()
        .items_center()
        .gap_2()
        .rounded(px(4.))
        .cursor_pointer()
        .hover(|s| s.bg(c(palette().active)))
        .whitespace_nowrap()
        .text_color(c(color))
        .child(icon(icon_name, 14., color))
        .child(div().flex_1().min_w_0().truncate().child(text.into()))
        // Key shortcuts mean nothing without a keyboard.
        .when(!crate::platform::TOUCH, |d| {
            d.child(
                div()
                    .flex_shrink_0()
                    .max_w(px(120.))
                    .truncate()
                    .text_xs()
                    .text_color(c(palette().placeholder))
                    .child(note.into()),
            )
        })
}

pub fn surface<E: Styled>(el: E) -> E {
    el.rounded(px(3.))
        .bg(c(palette().elevated))
        .border_1()
        .border_color(c(palette().border))
        .shadow_lg()
}

pub fn dialog<E: Styled>(el: E, width: f32) -> E {
    surface(el.w(px(width)).max_w_full().p_3().flex().flex_col().gap_2())
}

/// A window too narrow for side by side panes, like a phone held upright.
pub fn compact(width: Pixels) -> bool {
    width < px(600.)
}

pub fn dialog_header(title: impl IntoElement, close: impl IntoElement) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .child(div().text_sm().child(title))
        .child(close)
}

pub fn close_button(id: impl Into<ElementId>, tooltip: &'static str) -> Stateful<Div> {
    icon_button(id, "x", tooltip, palette().muted).tab_index(1)
}

fn base(id: impl Into<ElementId>, text: &str, bg: u32, fg: u32, hover: u32) -> Stateful<Div> {
    keyboard(div().id(id))
        .px_3()
        .h(px(26.))
        .font_weight(gpui::FontWeight::MEDIUM)
        .border_1()
        .border_color(c(palette().border))
        .flex()
        .items_center()
        .rounded(px(2.))
        .bg(c(bg))
        .text_xs()
        .text_color(c(fg))
        .cursor_pointer()
        .hover(move |s| s.bg(c(hover)))
        .child(text.to_string())
}

pub fn button(id: impl Into<ElementId>, text: &str) -> Stateful<Div> {
    base(
        id,
        text,
        palette().active,
        palette().text,
        palette().active_hover,
    )
}

pub fn primary_button(id: impl Into<ElementId>, text: &str) -> Stateful<Div> {
    base(id, text, accent(), on_accent(), accent_text())
}

pub fn label(text: &str) -> Div {
    div()
        .text_xs()
        .text_color(c(palette().muted))
        .child(text.to_string())
}

/// Square checkbox with a label. The caller attaches `on_click`.
pub fn checkbox(id: impl Into<ElementId>, checked: bool, text: &str) -> Stateful<Div> {
    keyboard(div().id(id))
        .h(px(22.))
        .px(px(4.))
        .flex()
        .items_center()
        .gap(px(6.))
        .cursor_pointer()
        .hover(|s| s.bg(c(palette().hover)))
        .focus(|s| s.bg(c(palette().hover)))
        .child(
            div()
                .size(px(14.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .border_2()
                .border_color(c(if checked { accent() } else { palette().border }))
                .bg(c(if checked { accent() } else { palette().element }))
                .when(checked, |d| d.child(icon("check", 10., on_accent()))),
        )
        .child(text.to_string())
}

pub fn keycap(text: String, lit: bool) -> Div {
    div()
        .min_w(px(24.))
        .h(px(24.))
        .px_1p5()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .border_1()
        .border_b_2()
        .border_color(c(if lit { accent() } else { palette().border }))
        .bg(c(palette().element))
        .text_sm()
        .text_color(c(if lit { accent_text() } else { palette().text }))
        .child(text)
}
