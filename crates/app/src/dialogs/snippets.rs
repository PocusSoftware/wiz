//! Snippet picker: filter the saved snippets and pick one to paste into the terminal in front.

use gpui::{
    Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, KeyDownEvent, Render,
    SharedString, Window, div, prelude::*, px,
};
use wiz_core::config::{Snippet, Snippets};

use super::field;
use crate::privacy;
use crate::theme::*;
use crate::widgets::input::{InputEvent, TextInput};
use crate::widgets::{button, close_button, dialog, icon_button, keyboard, primary_button};

pub enum SnippetEvent {
    /// The command to paste (without Enter, so it can be read first).
    Paste(String),
    Cancelled,
}

impl EventEmitter<SnippetEvent> for SnippetPicker {}

pub struct SnippetPicker {
    snippets: Snippets,
    filter: Entity<TextInput>,
    /// Row highlighted among the matches.
    selected: usize,
    error: Option<SharedString>,
    form: Option<Form>,
    name: Entity<TextInput>,
    command: Entity<TextInput>,
    focus: FocusHandle,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Form {
    New,
    Edit(usize),
}

/// Indices of the snippets whose name or command contains `query`, ignoring case.
fn matching(items: &[Snippet], query: &str) -> Vec<usize> {
    let query = query.trim().to_lowercase();
    items
        .iter()
        .enumerate()
        .filter(|(_, s)| {
            query.is_empty()
                || s.name.to_lowercase().contains(&query)
                || s.command.to_lowercase().contains(&query)
        })
        .map(|(i, _)| i)
        .collect()
}

impl SnippetPicker {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let (snippets, error) = match Snippets::load_current() {
            Ok(s) => (s, None),
            Err(e) => (
                Snippets::default(),
                Some(format!("Could not read snippets: {e}").into()),
            ),
        };
        let filter = cx.new(|cx| TextInput::new("Search snippets", false, cx));
        cx.subscribe(&filter, |t, _, _: &InputEvent, cx| {
            t.selected = 0;
            cx.notify();
        })
        .detach();
        let name = cx.new(|cx| TextInput::new("Name", false, cx));
        let command = cx.new(|cx| TextInput::new("Command", false, cx));
        Self {
            snippets,
            filter,
            selected: 0,
            error,
            form: None,
            name,
            command,
            focus: cx.focus_handle(),
        }
    }

    pub fn focus_first(&self, window: &mut Window, cx: &mut gpui::App) {
        window.focus(&self.filter.focus_handle(cx), cx);
    }

    fn matches(&self, cx: &gpui::App) -> Vec<usize> {
        matching(&self.snippets.items, self.filter.read(cx).value())
    }

    fn paste(&mut self, row: usize, cx: &mut Context<Self>) {
        if let Some(&i) = self.matches(cx).get(row) {
            cx.emit(SnippetEvent::Paste(self.snippets.items[i].command.clone()));
        }
    }

    fn open_form(&mut self, form: Form, window: &mut Window, cx: &mut Context<Self>) {
        let (name, command) = match form {
            Form::New => (String::new(), String::new()),
            Form::Edit(i) => {
                let Some(s) = self.snippets.items.get(i) else {
                    return;
                };
                (s.name.clone(), s.command.clone())
            }
        };
        self.name.update(cx, |i, _| i.set_value(&name));
        self.command.update(cx, |i, _| i.set_value(&command));
        self.form = Some(form);
        self.error = None;
        window.focus(&self.name.focus_handle(cx), cx);
        cx.notify();
    }

    fn close_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.form = None;
        self.error = None;
        window.focus(&self.filter.focus_handle(cx), cx);
        cx.notify();
    }

    fn save_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut list = self.snippets.clone();
        let index = match self.form {
            Some(Form::Edit(i)) => Some(i),
            _ => None,
        };
        if let Err(e) = list.put(
            index,
            self.name.read(cx).value(),
            self.command.read(cx).value(),
        ) {
            self.error = Some(e.into());
            cx.notify();
            return;
        }
        self.store(list, window, cx);
    }

    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Form::Edit(i)) = self.form else {
            return;
        };
        let mut list = self.snippets.clone();
        if i < list.items.len() {
            list.items.remove(i);
        }
        self.store(list, window, cx);
    }

    fn store(&mut self, list: Snippets, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(e) = list.save_current() {
            self.error = Some(format!("Could not save snippets: {e}").into());
            cx.notify();
            return;
        }
        self.snippets = list;
        self.close_form(window, cx);
    }

    fn step(&mut self, down: bool, cx: &mut Context<Self>) {
        let last = self.matches(cx).len().saturating_sub(1);
        self.selected = if down {
            (self.selected + 1).min(last)
        } else {
            self.selected.saturating_sub(1)
        };
        cx.notify();
    }
}

impl Focusable for SnippetPicker {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SnippetPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let matches = self.matches(cx);
        let form = self.form;
        let selected = self.selected.min(matches.len().saturating_sub(1));
        let rows = matches.iter().enumerate().map(|(row, &i)| {
            let s = &self.snippets.items[i];
            let first = s.command.lines().next().unwrap_or_default();
            let multiline = s.command.contains('\n');
            keyboard(div().id(("snippet", row)))
                .group("snippet-row")
                .flex()
                .items_center()
                .gap_2()
                .pl_2()
                .pr_1()
                .py(px(5.))
                .rounded(px(3.))
                .border_1()
                .border_color(gpui::transparent_black())
                .cursor_pointer()
                .when(row == selected, |d| d.bg(c(palette().active)))
                .hover(|s| s.bg(c(palette().hover)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .truncate()
                                .child(privacy::redact(&s.name).into_owned()),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_xs()
                                .font_family(mono())
                                .text_color(c(palette().placeholder))
                                .child(format!(
                                    "{}{}",
                                    privacy::redact(first),
                                    if multiline { " ..." } else { "" }
                                )),
                        ),
                )
                .when(!multiline, |d| {
                    d.child(
                        icon_button(("snip-edit", i), "pencil", "Edit", palette().muted)
                            .when(row != selected, |b| {
                                b.opacity(0.).group_hover("snippet-row", |s| s.opacity(1.))
                            })
                            .on_click(cx.listener(move |t, _, window, cx| {
                                cx.stop_propagation();
                                t.open_form(Form::Edit(i), window, cx);
                            })),
                    )
                })
                .on_click(cx.listener(move |t, _, _, cx| t.paste(row, cx)))
        });
        div()
            .id("snippet-picker")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|t, ev: &KeyDownEvent, window, cx| {
                match (t.form.is_some(), ev.keystroke.key.as_str()) {
                    (true, "enter") => t.save_form(window, cx),
                    (true, "escape") => t.close_form(window, cx),
                    (false, "enter") => t.paste(t.selected, cx),
                    (false, "down") => t.step(true, cx),
                    (false, "up") => t.step(false, cx),
                    (false, "escape") => cx.emit(SnippetEvent::Cancelled),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .map(|d| dialog(d, 440.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(div().flex_1().text_sm().child(match form {
                        None => "Snippets",
                        Some(Form::New) => "New snippet",
                        Some(Form::Edit(_)) => "Edit snippet",
                    }))
                    .when(form.is_none(), |d| {
                        d.child(
                            icon_button("snip-new", "plus", "New snippet", palette().muted)
                                .tab_index(1)
                                .on_click(cx.listener(|t, _, window, cx| {
                                    t.open_form(Form::New, window, cx)
                                })),
                        )
                    })
                    .child(
                        close_button("snip-close", "Close (Esc)")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(SnippetEvent::Cancelled))),
                    ),
            )
            .when(form.is_some(), |d| {
                d.child(field("Name", &self.name))
                    .child(field("Command", &self.command))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .when(matches!(form, Some(Form::Edit(_))), |d| {
                                d.child(
                                    button("snip-del", "Delete")
                                        .text_color(c(danger()))
                                        .on_click(
                                            cx.listener(|t, _, window, cx| t.delete(window, cx)),
                                        ),
                                )
                            })
                            .child(div().flex_1())
                            .child(
                                button("snip-cancel", "Cancel").on_click(
                                    cx.listener(|t, _, window, cx| t.close_form(window, cx)),
                                ),
                            )
                            .child(
                                primary_button("snip-save", "Save").on_click(
                                    cx.listener(|t, _, window, cx| t.save_form(window, cx)),
                                ),
                            ),
                    )
            })
            .when(form.is_none(), |d| {
                d.child(self.filter.clone()).child(
                    div()
                        .id("snippet-list")
                        .max_h(px(320.))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .children(rows)
                        .when(matches.is_empty(), |d| {
                            d.child(div().p_2().text_color(c(palette().muted)).child(
                                if self.snippets.items.is_empty() {
                                    "No snippets yet. Add one with +."
                                } else {
                                    "No snippets match."
                                },
                            ))
                        }),
                )
            })
            .children(self.error.clone().map(super::error))
            .when(form.is_none() && !matches.is_empty(), |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(c(palette().placeholder))
                        .child("Enter pastes without running it."),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snip(name: &str, command: &str) -> Snippet {
        Snippet {
            name: name.into(),
            command: command.into(),
        }
    }

    #[test]
    fn filter_matches_name_or_command_ignoring_case() {
        let items = [
            snip("Disk usage", "df -h"),
            snip("Logs", "journalctl -u SSH"),
        ];
        assert_eq!(matching(&items, ""), vec![0, 1]);
        assert_eq!(matching(&items, "  DISK "), vec![0]);
        assert_eq!(matching(&items, "ssh"), vec![1]);
        assert!(matching(&items, "nope").is_empty());
    }

    #[gpui::test]
    fn picker_pastes_the_chosen_command_without_enter(cx: &mut gpui::TestAppContext) {
        let _config = crate::testing::temp_config();
        let key = crate::testing::open_secrets();
        let items = vec![snip("Disk usage", "df -h"), snip("Logs", "journalctl -f")];
        Snippets { items }
            .save(&Snippets::default_path().unwrap(), &key)
            .unwrap();

        let picker = cx.new(SnippetPicker::new);
        let pasted = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let log = pasted.clone();
        cx.update(|cx| {
            cx.subscribe(&picker, move |_, ev: &SnippetEvent, _| {
                if let SnippetEvent::Paste(c) = ev {
                    log.borrow_mut().push(c.clone());
                }
            })
            .detach();
        });
        picker.update(cx, |p, cx| {
            p.step(true, cx);
            p.paste(p.selected, cx);
        });
        assert_eq!(*pasted.borrow(), vec!["journalctl -f".to_string()]);
    }

    #[gpui::test]
    fn picker_saves_a_new_snippet(cx: &mut gpui::TestAppContext) {
        let _config = crate::testing::temp_config();
        let key = crate::testing::open_secrets();

        let (picker, cx) = cx.add_window_view(|_, cx| SnippetPicker::new(cx));
        picker.update_in(cx, |p, window, cx| {
            p.open_form(Form::New, window, cx);
            p.name.update(cx, |i, _| i.set_value("Disk usage"));
            p.command.update(cx, |i, _| i.set_value("df -h"));
            p.save_form(window, cx);
            assert_eq!(p.form, None);
            assert_eq!(p.snippets.items, vec![snip("Disk usage", "df -h")]);
        });
        let saved = Snippets::load(&Snippets::default_path().unwrap(), &key).unwrap();
        assert_eq!(saved.items, vec![snip("Disk usage", "df -h")]);
    }

    #[gpui::test]
    fn picker_edits_and_deletes_a_snippet(cx: &mut gpui::TestAppContext) {
        let _config = crate::testing::temp_config();
        let key = crate::testing::open_secrets();
        let items = vec![snip("Disk usage", "df -h"), snip("Logs", "journalctl -f")];
        Snippets { items }
            .save(&Snippets::default_path().unwrap(), &key)
            .unwrap();

        let (picker, cx) = cx.add_window_view(|_, cx| SnippetPicker::new(cx));
        picker.update_in(cx, |p, window, cx| {
            p.open_form(Form::Edit(1), window, cx);
            assert_eq!(p.command.read(cx).value(), "journalctl -f");
            p.command
                .update(cx, |i, _| i.set_value("journalctl -fu ssh"));
            p.save_form(window, cx);
            assert_eq!(p.snippets.items[1], snip("Logs", "journalctl -fu ssh"));
            p.open_form(Form::Edit(0), window, cx);
            p.delete(window, cx);
            assert_eq!(p.form, None);
        });
        let saved = Snippets::load(&Snippets::default_path().unwrap(), &key).unwrap();
        assert_eq!(saved.items, vec![snip("Logs", "journalctl -fu ssh")]);
    }
}
