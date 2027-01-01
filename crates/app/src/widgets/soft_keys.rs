//! The on-screen keyboard. What it types arrives as text and is replayed as key presses, so
//! the terminal and text inputs, which read keys, work with it unchanged.

use std::cell::Cell;
use std::ops::Range;

use gpui::{
    App, Bounds, FocusHandle, InputHandler, IntoElement, Keystroke, Modifiers, MouseButton, Pixels,
    Point, UTF16Selection, Window, canvas, div, prelude::*, px,
};

use super::{button, primary_button};

thread_local! {
    /// Modifiers picked on the key row, held for the next key only.
    static HELD: Cell<Modifiers> = Cell::new(Modifiers::default());
}

/// The text the keyboard edits: one space with the caret after it, so backspace always has
/// something to delete (and reports it) while the real text stays with the view.
const DOC: &str = " ";

struct Bridge;

impl InputHandler for Bridge {
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut App,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: DOC.len()..DOC.len(),
            reversed: false,
        })
    }

    fn marked_text_range(&mut self, _: &mut Window, _: &mut App) -> Option<Range<usize>> {
        None
    }

    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut App,
    ) -> Option<String> {
        let range = range.start.min(DOC.len())..range.end.min(DOC.len());
        let text = DOC.get(range.clone())?.to_string();
        *adjusted = Some(range);
        Some(text)
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut App,
    ) {
        if text.is_empty() && range.is_some_and(|r| !r.is_empty()) {
            press("backspace", None, window, cx);
        }
        for ch in text.chars() {
            match ch {
                '\n' | '\r' => press("enter", None, window, cx),
                '\t' => press("tab", None, window, cx),
                ' ' => press("space", Some(" "), window, cx),
                c => {
                    let typed = c.to_string();
                    press(&c.to_lowercase().to_string(), Some(&typed), window, cx);
                }
            }
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.replace_text_in_range(range, text, window, cx);
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut App) {}

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Window,
        _: &mut App,
    ) -> Option<Bounds<Pixels>> {
        None
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut App,
    ) -> Option<usize> {
        None
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut App) -> Option<usize> {
        Some(DOC.len())
    }
}

/// Send a key press to the focused view, with the modifiers held on the key row.
fn press(key: &str, key_char: Option<&str>, window: &mut Window, cx: &mut App) {
    let modifiers = HELD.replace(Modifiers::default());
    window.dispatch_keystroke(
        Keystroke {
            modifiers,
            key: key.to_string(),
            key_char: key_char.map(str::to_string),
        },
        cx,
    );
    window.refresh();
}

/// Hands typing on the on-screen keyboard to `focus` while it has focus. Platforms
/// without one keep their own key handling.
pub fn soft_keyboard(focus: &FocusHandle) -> impl IntoElement {
    let focus = focus.clone();
    canvas(
        |_, _, _| {},
        move |_, _, window, cx| {
            if crate::platform::TOUCH {
                window.handle_input(&focus, Bridge, cx);
            }
        },
    )
    .absolute()
    .size_0()
}

/// Keys the on-screen keyboard lacks: Esc, Tab, Ctrl and Alt for the next key, and arrows.
pub fn key_row() -> impl IntoElement {
    let held = HELD.get();
    let key = |label: &'static str, key: &'static str| {
        button(label, label).on_click(move |_, window, cx| press(key, None, window, cx))
    };
    let modifier = |label: &'static str, on: bool, set: fn(&mut Modifiers, bool)| {
        if on {
            primary_button(label, label)
        } else {
            button(label, label)
        }
        .on_click(move |_, window, _| {
            let mut m = HELD.get();
            set(&mut m, !on);
            HELD.set(m);
            window.refresh();
        })
    };
    div()
        .id("key-row")
        .flex_none()
        .flex()
        .gap_1()
        .px_1()
        .py_1()
        .overflow_x_scroll()
        // Keeps the press from reaching the terminal under it, which would start a selection.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(key("Esc", "escape"))
        .child(key("Tab", "tab"))
        .child(modifier("Ctrl", held.control, |m, v| m.control = v))
        .child(modifier("Alt", held.alt, |m, v| m.alt = v))
        .child(key("←", "left"))
        .child(key("↓", "down"))
        .child(key("↑", "up"))
        .child(key("→", "right"))
        .children(
            ["|", "~", "/", "-"]
                .map(|c| button(c, c).on_click(move |_, window, cx| press(c, Some(c), window, cx))),
        )
        .min_h(px(34.))
}

#[cfg(test)]
mod tests {
    use gpui::{Context, KeyDownEvent, Render, TestAppContext};

    use super::*;

    struct Keys {
        focus: FocusHandle,
        seen: Vec<(String, Option<String>, bool)>,
    }

    impl Render for Keys {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .track_focus(&self.focus)
                .size_full()
                .on_key_down(cx.listener(|t, ev: &KeyDownEvent, _, _| {
                    let k = &ev.keystroke;
                    t.seen
                        .push((k.key.clone(), k.key_char.clone(), k.modifiers.control));
                }))
        }
    }

    #[gpui::test]
    fn typed_text_arrives_as_key_presses(cx: &mut TestAppContext) {
        let (view, cx) = cx.add_window_view(|_, cx| Keys {
            focus: cx.focus_handle(),
            seen: Vec::new(),
        });
        cx.update(|window, cx| window.focus(&view.read(cx).focus.clone(), cx));
        cx.run_until_parked();
        cx.update(|window, cx| {
            Bridge.replace_text_in_range(None, "aB \n", window, cx);
            Bridge.replace_text_in_range(Some(0..1), "", window, cx);
            HELD.set(Modifiers::control());
            Bridge.replace_text_in_range(None, "c", window, cx);
            Bridge.replace_text_in_range(None, "d", window, cx);
        });
        let key = |k: &str, ch: Option<&str>, ctrl| (k.to_string(), ch.map(str::to_string), ctrl);
        assert_eq!(
            view.read_with(cx, |v, _| v.seen.clone()),
            [
                key("a", Some("a"), false),
                key("b", Some("B"), false),
                key("space", Some(" "), false),
                key("enter", Some("\n"), false),
                key("backspace", None, false),
                key("c", Some("c"), true),
                key("d", Some("d"), false),
            ]
        );
    }
}
