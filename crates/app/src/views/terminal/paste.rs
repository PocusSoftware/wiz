//! Clipboard confirmation for input that can run commands when pasted.

use gpui::PromptLevel;
use zeroize::Zeroizing;

use super::*;

fn preview(text: &str) -> String {
    if crate::privacy::hide() {
        return "Preview hidden while sensitive information is hidden.".into();
    }
    let mut out = String::new();
    let mut lines = 1;
    for (i, ch) in text.chars().enumerate() {
        if i >= 500 || lines > 8 {
            out.push('…');
            break;
        }
        match ch {
            '\n' => {
                lines += 1;
                out.push('\n');
            }
            '\r' => out.push('␍'),
            '\t' => out.push('⇥'),
            c if c.is_control() => out.extend(c.escape_default()),
            c => out.push(c),
        }
    }
    out
}

impl TerminalView {
    pub(super) fn paste_clipboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else {
            return;
        };
        let text = Zeroizing::new(text);
        let bracketed = self.term.term.mode().contains(TermMode::BRACKETED_PASTE);
        if !text.contains('\x1b') && (bracketed || !text.contains(['\n', '\r'])) {
            self.paste(&text, cx);
            return;
        }
        let answer = window.prompt(
            PromptLevel::Warning,
            "Paste into the terminal? Commands may run immediately.",
            Some(&preview(&text)),
            &["Cancel", "Paste"],
            cx,
        );
        let input = self.input.downgrade();
        cx.spawn(async move |this, cx| {
            if let Ok(1) = answer.await {
                this.update(cx, |t, cx| {
                    if input.upgrade().is_some_and(|s| t.input.same_channel(&s)) {
                        t.paste(&text, cx);
                    }
                })
                .ok();
            }
        })
        .detach();
    }
}
