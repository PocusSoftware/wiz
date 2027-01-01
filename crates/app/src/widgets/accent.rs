//! The color picker for the accent or the blur tint: gray or none, preset swatches, a custom
//! color square and a #RRGGBB field.

use std::{cell::Cell, rc::Rc};

use gpui::{
    Anchor, AnchoredPositionMode, Bounds, Context, Div, Entity, EventEmitter, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Render, SharedString,
    Window, anchored, canvas, deferred, div, linear_color_stop, linear_gradient, point, prelude::*,
    px,
};
use wiz_core::config::Settings;

use crate::theme::*;
use crate::widgets::anim::fade_in;
use crate::widgets::input::{InputEvent, TextInput};
use crate::widgets::{icon, keyboard, tip};

const PICKER_W: f32 = 200.;
const PLANE_H: f32 = 120.;
const HUE_H: f32 = 14.;
const GRAY: u32 = 0x8b8b90;

/// Colors offered as swatches, the default first.
const SWATCHES: &[(&str, u32)] = &[
    ("Blue", DEFAULT_ACCENT),
    ("Orange", 0xf05a29),
    ("Red", 0xe5484d),
    ("Pink", 0xd6409f),
    ("Purple", 0x8e4ec6),
    ("Sky", 0x0090ff),
    ("Teal", 0x12a594),
    ("Green", 0x46a758),
    ("White", 0xffffff),
];

#[derive(Debug, Clone, Copy, PartialEq)]
enum Drag {
    Plane,
    Hue,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Target {
    Accent,
    BlurTint,
}

impl Target {
    fn current(self, s: &Settings) -> Option<u32> {
        match self {
            Self::Accent => s
                .colorful()
                .then(|| parse_hex(&s.accent_color()).unwrap_or(DEFAULT_ACCENT)),
            Self::BlurTint => parse_hex(&s.blur_tint()),
        }
    }

    fn set(self, s: &mut Settings, rgb: Option<u32>) {
        match (self, rgb) {
            (Self::Accent, Some(rgb)) => {
                s.accent_color = Some(format!("#{rgb:06x}"));
                s.colorful = Some(true);
            }
            (Self::Accent, None) => s.colorful = Some(false),
            (Self::BlurTint, rgb) => s.blur_tint = rgb.map(|rgb| format!("#{rgb:06x}")),
        }
    }

    fn id(self, part: &str) -> gpui::ElementId {
        let name = match self {
            Self::Accent => "accent",
            Self::BlurTint => "tint",
        };
        gpui::ElementId::Name(format!("{name}-{part}").into())
    }
}

pub enum AccentEvent {
    Changed,
    Failed(SharedString),
}

pub struct AccentPicker {
    target: Target,
    hex: Entity<TextInput>,
    size: f32,
    open: bool,
    drag: Option<Drag>,
    plane: Rc<Cell<Bounds<Pixels>>>,
    hue: Rc<Cell<Bounds<Pixels>>>,
}

impl EventEmitter<AccentEvent> for AccentPicker {}

/// Hue (0 to 360), saturation and value (0 to 1) as #RRGGBB.
fn hsv_to_rgb((h, s, v): (f32, f32, f32)) -> u32 {
    let channel = |n: f32| {
        let k = (n + h / 60.) % 6.;
        let x = v - v * s * k.min(4. - k).clamp(0., 1.);
        (x * 255.).round() as u32
    };
    channel(5.) << 16 | channel(3.) << 8 | channel(1.)
}

/// Inverse of `hsv_to_rgb`.
fn rgb_to_hsv(rgb: u32) -> (f32, f32, f32) {
    let [r, g, b] = [16, 8, 0].map(|shift| ((rgb >> shift) & 0xff) as f32 / 255.);
    let max = r.max(g).max(b);
    let d = max - r.min(g).min(b);
    let h = match () {
        _ if d == 0. => 0.,
        _ if max == r => ((g - b) / d).rem_euclid(6.),
        _ if max == g => (b - r) / d + 2.,
        _ => (r - g) / d + 4.,
    };
    (h * 60., if max == 0. { 0. } else { d / max }, max)
}

fn swatch(id: impl Into<gpui::ElementId>, size: f32, on: bool, check: u32) -> gpui::Stateful<Div> {
    keyboard(div().id(id))
        .focus(|s| s.border_color(c(palette().muted)))
        .size(px(size))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(size * 0.3))
        .border_2()
        .border_color(c(if on { palette().text } else { bg() }))
        .cursor_pointer()
        .when(on, |d| {
            d.child(fade_in(icon("check", size * 0.45, check), "accent-check"))
        })
}

impl AccentPicker {
    pub fn new(target: Target, size: f32, cx: &mut Context<Self>) -> Self {
        let placeholder = match target {
            Target::Accent => "#3a63ec",
            Target::BlurTint => "None",
        };
        let hex = cx.new(|cx| TextInput::new(placeholder, false, cx));
        cx.subscribe(&hex, move |t, input, _: &InputEvent, cx| {
            if let Some(rgb) = parse_hex(input.read(cx).value()) {
                t.save(|s| target.set(s, Some(rgb)), cx);
            }
        })
        .detach();
        let this = Self {
            target,
            hex,
            size,
            open: false,
            drag: None,
            plane: Rc::default(),
            hue: Rc::default(),
        };
        this.load(cx);
        this
    }

    pub fn load(&self, cx: &mut gpui::App) {
        let s = crate::prefs::get();
        let hex = match self.target {
            Target::Accent => s.accent_color(),
            Target::BlurTint => s.blur_tint(),
        };
        self.hex.update(cx, |i, _| i.set_value(&hex));
    }

    fn save(&mut self, f: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
        match crate::prefs::update(f) {
            Ok(()) => cx.emit(AccentEvent::Changed),
            Err(e) => cx.emit(AccentEvent::Failed(
                format!("Could not save settings: {e}").into(),
            )),
        }
        cx.notify();
    }

    fn pick(&mut self, rgb: Option<u32>, cx: &mut Context<Self>) {
        let target = self.target;
        self.save(|s| target.set(s, rgb), cx);
        self.load(cx);
    }

    fn shown(&self, cx: &gpui::App) -> u32 {
        parse_hex(self.hex.read(cx).value()).unwrap_or_else(|| match self.target {
            Target::Accent => accent(),
            Target::BlurTint => bg(),
        })
    }

    fn panel(&self, cx: &mut Context<Self>) -> Div {
        let rgb = self.shown(cx);
        let (h, s, v) = rgb_to_hsv(rgb);
        let hue_color = |deg: f32| c(hsv_to_rgb((deg, 1., 1.)));
        let (plane, hue) = (self.plane.clone(), self.hue.clone());
        let marker = |left: f32, top: f32, w: f32, h: f32| {
            div()
                .absolute()
                .left(px(left - w / 2.))
                .top(px(top - h / 2.))
                .w(px(w))
                .h(px(h))
                .rounded_full()
                .border_2()
                .border_color(c(0xffffff))
        };
        div()
            .p_3()
            .rounded(px(6.))
            .bg(c(palette().elevated))
            .border_1()
            .border_color(c(palette().border))
            .shadow_lg()
            .occlude()
            .on_mouse_down_out(cx.listener(|t, _, _, cx| {
                t.open = false;
                cx.notify();
            }))
            .on_mouse_move(cx.listener(|t, ev: &MouseMoveEvent, _, cx| {
                if t.drag.is_some() {
                    t.pick_at(ev.position, cx);
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::end_drag))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::end_drag))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .w(px(PICKER_W))
                    .child(
                        div()
                            .relative()
                            .w(px(PICKER_W))
                            .h(px(PLANE_H))
                            .rounded(px(2.))
                            .overflow_hidden()
                            .cursor_crosshair()
                            .bg(hue_color(h))
                            .child(div().absolute().size_full().bg(linear_gradient(
                                90.,
                                linear_color_stop(gpui::white(), 0.),
                                linear_color_stop(gpui::white().opacity(0.), 1.),
                            )))
                            .child(div().absolute().size_full().bg(linear_gradient(
                                180.,
                                linear_color_stop(gpui::black().opacity(0.), 0.),
                                linear_color_stop(gpui::black(), 1.),
                            )))
                            .child(marker(s * PICKER_W, (1. - v) * PLANE_H, 10., 10.))
                            .child(
                                canvas(move |b, _, _| plane.set(b), |_, _, _, _| {})
                                    .absolute()
                                    .size_full(),
                            )
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|t, ev: &MouseDownEvent, _, cx| {
                                    t.drag = Some(Drag::Plane);
                                    t.pick_at(ev.position, cx);
                                }),
                            ),
                    )
                    .child(
                        div()
                            .relative()
                            .w(px(PICKER_W))
                            .h(px(HUE_H))
                            .rounded(px(2.))
                            .overflow_hidden()
                            .cursor_pointer()
                            .flex()
                            .children((0..6).map(|k| {
                                div().flex_1().h_full().bg(linear_gradient(
                                    90.,
                                    linear_color_stop(hue_color(k as f32 * 60.), 0.),
                                    linear_color_stop(hue_color((k + 1) as f32 * 60.), 1.),
                                ))
                            }))
                            .child(marker(h / 360. * PICKER_W, HUE_H / 2., 6., HUE_H))
                            .child(
                                canvas(move |b, _, _| hue.set(b), |_, _, _, _| {})
                                    .absolute()
                                    .size_full(),
                            )
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|t, ev: &MouseDownEvent, _, cx| {
                                    t.drag = Some(Drag::Hue);
                                    t.pick_at(ev.position, cx);
                                }),
                            ),
                    ),
            )
    }

    /// Move the dragged part of the picker to the mouse. Only the field changes while
    /// dragging, the setting is saved when the button is released.
    fn pick_at(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(drag) = self.drag else {
            return;
        };
        let share = |b: Bounds<Pixels>| {
            (
                ((pos.x - b.origin.x) / b.size.width).clamp(0., 1.),
                ((pos.y - b.origin.y) / b.size.height).clamp(0., 1.),
            )
        };
        let (h, s, v) = rgb_to_hsv(self.shown(cx));
        let hsv = match drag {
            Drag::Plane => {
                let (x, y) = share(self.plane.get());
                (h, x, 1. - y)
            }
            Drag::Hue => (share(self.hue.get()).0 * 360., s, v),
        };
        let hex = format!("#{:06x}", hsv_to_rgb(hsv));
        self.hex.update(cx, |i, _| i.set_value(&hex));
        cx.notify();
    }

    fn end_drag(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.drag.take().is_some()
            && let Some(rgb) = parse_hex(self.hex.read(cx).value())
        {
            self.pick(Some(rgb), cx);
        }
    }
}

impl Render for AccentPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let target = self.target;
        let current = target.current(&crate::prefs::get());
        let preset = current.is_none_or(|rgb| SWATCHES.iter().any(|&(_, s)| s == rgb));
        let (none_color, none_tip) = match target {
            Target::Accent => (GRAY, "Gray, no colors"),
            Target::BlurTint => (palette().border, "No tint"),
        };
        let size = self.size;
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1p5()
            .child(
                swatch(target.id("none"), size, current.is_none(), 0xffffff)
                    .bg(c(none_color))
                    .tooltip(tip(none_tip))
                    .on_click(cx.listener(|t, _, _, cx| t.pick(None, cx))),
            )
            .children(SWATCHES.iter().enumerate().map(|(i, &(name, rgb))| {
                swatch(
                    target.id(&i.to_string()),
                    size,
                    current == Some(rgb),
                    if rgb == 0xffffff { 0x000000 } else { 0xffffff },
                )
                .bg(c(rgb))
                .tooltip(tip(name))
                .on_click(cx.listener(move |t, _, _, cx| t.pick(Some(rgb), cx)))
            }))
            .child(
                div()
                    .relative()
                    .child(
                        swatch(target.id("custom"), size, !preset, 0xffffff)
                            .bg(linear_gradient(
                                45.,
                                linear_color_stop(c(0xe5484d), 0.),
                                linear_color_stop(c(0x0090ff), 1.),
                            ))
                            .tooltip(tip("Custom color"))
                            .on_click(cx.listener(|t, _, _, cx| {
                                t.open = true;
                                cx.notify();
                            })),
                    )
                    .when(self.open, |d| {
                        d.child(deferred(
                            anchored()
                                .position_mode(AnchoredPositionMode::Local)
                                .position(point(px(size), px(size + 6.)))
                                .anchor(Anchor::TopRight)
                                .snap_to_window_with_margin(px(8.))
                                .child(self.panel(cx)),
                        ))
                    }),
            )
            .child(div().ml_1().w(px(90.)).child(self.hex.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picker_colors_round_trip() {
        for rgb in [0xf05a29, 0x3e63dd, 0xffffff, 0x000000, 0x808080, 0x12a594] {
            assert_eq!(hsv_to_rgb(rgb_to_hsv(rgb)), rgb, "{rgb:06x}");
        }
        assert_eq!(hsv_to_rgb((0., 1., 1.)), 0xff0000);
        assert_eq!(hsv_to_rgb((120., 1., 1.)), 0x00ff00);
        assert_eq!(hsv_to_rgb((240., 1., 1.)), 0x0000ff);
    }
}
