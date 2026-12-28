//! Dialogs shown over the window, each its own view: add/edit host, quick connect, the
//! snippet picker, the master password, and the questions a server asks during login.

pub mod code;
pub mod host_form;
pub mod import;
pub mod quick_connect;
pub mod snippets;
pub mod unlock;

use gpui::{Context, Div, Entity, SharedString, Stateful, div, prelude::*};

use crate::theme::*;
use crate::widgets::input::TextInput;
use crate::widgets::{button, label, primary_button};

fn field(name: &str, input: &Entity<TextInput>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(label(name))
        .child(input.clone())
}

fn choice(id: &'static str, text: &str, picked: bool) -> Stateful<Div> {
    button(id, text)
        .tab_index(1)
        .when(picked, |b| b.bg(c(accent())).text_color(c(on_accent())))
}

fn error(message: SharedString) -> Div {
    div().text_xs().text_color(c(palette().red)).child(message)
}

fn actions<T: 'static>(
    cancel_id: &'static str,
    submit_id: &'static str,
    text: &str,
    cancel: fn(&mut Context<T>),
    submit: fn(&mut T, &mut Context<T>),
    cx: &mut Context<T>,
) -> Div {
    div()
        .flex()
        .justify_end()
        .gap_2()
        .child(
            button(cancel_id, "Cancel")
                .tab_index(1)
                .on_click(cx.listener(move |_, _, _, cx| cancel(cx))),
        )
        .child(
            primary_button(submit_id, text)
                .tab_index(1)
                .on_click(cx.listener(move |t, _, _, cx| submit(t, cx))),
        )
}
