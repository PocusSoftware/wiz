//! A horizontal slider from 0 to 100 that snaps to a marked default when dragged near it.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    Bounds, Context, EventEmitter, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, Render, Window, canvas, div, prelude::*, px,
};

use crate::theme::*;

const SNAP: u32 = 5;
const THUMB: f32 = 14.;

pub enum SliderEvent {
    Moved(u32),
    Released(u32),
}

pub struct Slider {
    value: u32,
    detent: u32,
    width: f32,
    dragging: bool,
    track: Rc<Cell<Bounds<Pixels>>>,
}

impl EventEmitter<SliderEvent> for Slider {}

fn snap(raw: f32, detent: u32) -> u32 {
    let v = raw.clamp(0., 100.).round() as u32;
    if v.abs_diff(detent) <= SNAP {
        detent
    } else {
        v
    }
}

impl Slider {
    pub fn new(value: u32, detent: u32, width: f32) -> Self {
        Self {
            value: value.min(100),
            detent,
            width,
            dragging: false,
            track: Rc::default(),
        }
    }

    pub fn set_value(&mut self, value: u32) {
        self.value = value.min(100);
    }

    fn pick(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let b = self.track.get();
        let share = (pos.x - b.origin.x) / b.size.width;
        let v = snap(share * 100., self.detent);
        if v != self.value {
            self.value = v;
            cx.emit(SliderEvent::Moved(v));
            cx.notify();
        }
    }

    fn release(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.dragging) {
            cx.emit(SliderEvent::Released(self.value));
            cx.notify();
        }
    }
}

impl Render for Slider {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let w = self.width;
        let at = |v: u32| v as f32 / 100. * w;
        let track = self.track.clone();
        div()
            .id("slider")
            .relative()
            .w(px(w))
            .h(px(THUMB + 4.))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|t, ev: &MouseDownEvent, _, cx| {
                    t.dragging = true;
                    t.pick(ev.position, cx);
                }),
            )
            .on_mouse_move(cx.listener(|t, ev: &MouseMoveEvent, _, cx| {
                if t.dragging {
                    t.pick(ev.position, cx);
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::release))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::release))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(THUMB / 2.))
                    .h(px(4.))
                    .rounded_full()
                    .bg(c(palette().element))
                    .child(
                        div()
                            .h_full()
                            .w(px(at(self.value)))
                            .rounded_full()
                            .bg(c(accent())),
                    )
                    .child(
                        canvas(move |b, _, _| track.set(b), |_, _, _, _| {})
                            .absolute()
                            .size_full(),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .left(px(at(self.detent) - 1.))
                    .top(px(1.))
                    .w(px(2.))
                    .h(px(THUMB + 2.))
                    .rounded_full()
                    .bg(c(palette().muted)),
            )
            .child(
                div()
                    .absolute()
                    .left(px(at(self.value) - THUMB / 2.))
                    .top(px(2.))
                    .size(px(THUMB))
                    .rounded_full()
                    .bg(c(0xffffff))
                    .border_2()
                    .border_color(c(accent())),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drags_near_the_default_stick_to_it() {
        assert_eq!(snap(47., 50), 50);
        assert_eq!(snap(55.4, 50), 50);
        assert_eq!(snap(56., 50), 56);
        assert_eq!(snap(20.2, 50), 20);
        assert_eq!(snap(-8., 50), 0);
        assert_eq!(snap(140., 50), 100);
    }
}
