//! Process-wide settings: loaded once, changed through `update`, which applies the effects
//! (privacy engine, secret store) and saves `settings.toml`.

use std::sync::{Arc, PoisonError, RwLock};

use wiz_core::config::Settings;

use crate::{privacy, theme};

static PREFS: RwLock<Option<Arc<Settings>>> = RwLock::new(None);

fn apply(s: &Settings) {
    privacy::configure(s);
    theme::set_look(s.appearance(), s.contrast());
    theme::set_oled(s.oled_black());
    theme::set_blur(s.blur_shown() && crate::platform::blur_available());
    theme::set_blur_amount(s.blur_amount());
    theme::set_blur_tint(theme::parse_hex(&s.blur_tint()));
    theme::set_blur_tint_amount(s.blur_tint_amount());
    theme::set_monochrome(!s.colorful());
    theme::set_accent(theme::parse_hex(&s.accent_color()).unwrap_or(theme::DEFAULT_ACCENT));
    wiz_core::secrets::set_store(wiz_core::secrets::Store::from_setting(&s.secret_store()));
    let socket = s.agent_socket();
    wiz_core::session::set_agent_socket(
        (!socket.is_empty()).then(|| wiz_core::config::expand_home(&socket)),
    );
}

pub fn init(s: Settings) {
    apply(&s);
    *PREFS.write().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(s));
}

/// Cheap snapshot of the current settings.
pub fn get() -> Arc<Settings> {
    PREFS
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
        .unwrap_or_default()
}

/// Change settings, apply them and write the file. The in-memory change sticks even if the
/// write fails (the error is returned so the UI can say so).
pub fn update(f: impl FnOnce(&mut Settings)) -> wiz_core::Result<()> {
    let mut s = (*get()).clone();
    f(&mut s);
    apply(&s);
    *PREFS.write().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(s.clone()));
    s.save()
}
