//! Small, quick motion: ease-out fades and a few pixels of rise. Nothing loops.

use std::time::Duration;

/// Duration in ms, or effectively instant when animations are switched off.
fn ms(n: u64) -> Duration {
    if crate::prefs::get().animate() {
        Duration::from_millis(n)
    } else {
        Duration::from_millis(1)
    }
}

use gpui::{
    Animation, AnimationExt, Div, ElementId, IntoElement, ParentElement, Styled, div,
    ease_out_quint, px, relative,
};

/// Fade in over 140 ms. Use an id that changes when the animation should replay.
pub fn fade_in<E: Styled + IntoElement + 'static>(
    el: E,
    id: impl Into<ElementId>,
) -> impl IntoElement {
    el.with_animation(
        id,
        Animation::new(ms(140)).with_easing(ease_out_quint()),
        Styled::opacity,
    )
}

/// Short fade for switching pages and tabs. It starts half visible: from nothing, even a
/// quick fade reads as a blank pause before the page shows up.
pub fn page_in<E: Styled + IntoElement + 'static>(
    el: E,
    id: impl Into<ElementId>,
) -> impl IntoElement {
    el.with_animation(
        id,
        Animation::new(ms(80)).with_easing(ease_out_quint()),
        |el, t| el.opacity(0.5 + 0.5 * t),
    )
}

/// Fade in while rising 8 px, for dialogs and menus.
pub fn pop_in<E: Styled + IntoElement + 'static>(
    el: E,
    id: impl Into<ElementId>,
) -> impl IntoElement {
    el.with_animation(
        id,
        Animation::new(ms(170)).with_easing(ease_out_quint()),
        |el, t| el.opacity(t).mt(px((1.0 - t) * 8.0)),
    )
}

fn lagged(lag: f32, dur: f32) -> Animation {
    let total = dur + lag;
    let ease = ease_out_quint();
    Animation::new(ms(total as u64))
        .with_easing(move |t| ease(((t * total - lag) / dur).clamp(0., 1.)))
}

pub fn rise_in<E: Styled + IntoElement + 'static>(
    el: E,
    id: impl Into<ElementId>,
    lag: f32,
) -> impl IntoElement {
    el.with_animation(id, lagged(lag, 170.), |el, t| {
        el.opacity(t).mt(px((1.0 - t) * 8.0))
    })
}

/// Like `pop_in`, started `index * 35 ms` later so a row of cards cascades.
pub fn stagger_in<E: Styled + IntoElement + 'static>(
    el: E,
    id: impl Into<ElementId>,
    index: usize,
) -> impl IntoElement {
    rise_in(el, id, (index.min(8) as f32) * 35.0)
}

pub fn slide_in<E: Styled + IntoElement + 'static>(
    el: E,
    id: impl Into<ElementId>,
    back: bool,
) -> impl IntoElement {
    let from = if back { -28. } else { 28. };
    el.with_animation(
        id,
        Animation::new(ms(260)).with_easing(ease_out_quint()),
        move |el, t| el.relative().left(px((1.0 - t) * from)).opacity(t),
    )
}

pub fn stretch<E: Styled + IntoElement + 'static>(
    el: E,
    id: impl Into<ElementId>,
    from: f32,
    to: f32,
) -> impl IntoElement {
    el.with_animation(id, lagged(0., 520.), move |el, t| {
        el.w(relative(from + (to - from) * t))
    })
}

pub fn drift_in<E: Styled + IntoElement + 'static>(
    el: E,
    id: impl Into<ElementId>,
) -> impl IntoElement {
    el.with_animation(id, lagged(0., 9000.), |el, t| {
        let grow = 12. + 36. * t;
        el.absolute()
            .left(px(-grow))
            .right(px(-grow))
            .top(px(-grow * 0.64))
            .bottom(px(-grow * 0.64))
            .opacity((t * 8.).min(1.))
    })
}

pub fn fade_between<E: Styled + IntoElement + 'static>(
    el: E,
    id: impl Into<ElementId>,
    from: f32,
    to: f32,
) -> impl IntoElement {
    el.with_animation(id, lagged(0., 480.), move |el, t| {
        el.opacity(from + (to - from) * t)
    })
}

pub fn letters(text: &str, name: &'static str, salt: usize, delay: usize) -> Div {
    const DUR: f32 = 420.;
    const STEP: f32 = 24.;
    div()
        .flex()
        .flex_wrap()
        .children(text.chars().enumerate().map(move |(i, ch)| {
            let lag = (delay + i) as f32 * STEP;
            div()
                .child(if ch == ' ' {
                    '\u{a0}'.to_string()
                } else {
                    ch.to_string()
                })
                .with_animation((name, salt * 4096 + i), lagged(lag, DUR), |el, t| {
                    el.relative().top(px((1. - t) * 14.)).opacity(t)
                })
        }))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    pub value: f32,
    pub velocity: f32,
    pub target: f32,
}

impl Spring {
    const RESPONSE: f32 = 0.3;

    pub fn new(value: f32) -> Self {
        Self {
            value,
            velocity: 0.,
            target: value,
        }
    }

    pub fn step(&mut self, dt: f32) -> bool {
        let k = (std::f32::consts::TAU / Self::RESPONSE).powi(2);
        let c = 4. * std::f32::consts::PI / Self::RESPONSE;
        let dt = dt.min(1. / 30.);
        self.velocity += (-k * (self.value - self.target) - c * self.velocity) * dt;
        self.value += self.velocity * dt;
        let settled = (self.value - self.target).abs() < 1e-3 && self.velocity.abs() < 1e-2;
        if settled || !crate::prefs::get().animate() {
            *self = Self::new(self.target);
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settle(s: &mut Spring) -> usize {
        (1..=600)
            .find(|_| !s.step(1. / 60.))
            .expect("spring settles")
    }

    #[test]
    fn spring_settles_exactly_on_its_target() {
        let mut s = Spring::new(0.);
        s.target = 0.5;
        let frames = settle(&mut s);
        assert!(frames < 60, "{frames}");
        assert_eq!(s, Spring::new(0.5));
    }

    #[test]
    fn retargeting_keeps_the_speed() {
        let mut s = Spring::new(0.);
        s.target = 1.;
        (0..5).for_each(|_| {
            s.step(1. / 60.);
        });
        let (value, velocity) = (s.value, s.velocity);
        assert!(velocity > 0.);
        s.target = 0.;
        assert_eq!((s.value, s.velocity), (value, velocity));
        let mut still = Spring::new(value);
        still.target = 0.;
        s.step(1. / 60.);
        still.step(1. / 60.);
        assert!(s.value > still.value, "{s:?} {still:?}");
        settle(&mut s);
        assert_eq!(s, Spring::new(0.));
    }

    #[test]
    fn a_settled_spring_does_not_ask_for_frames() {
        assert!(!Spring::new(0.25).step(1. / 60.));
    }
}
