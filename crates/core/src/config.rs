//! Everything the app keeps on disk besides secrets: saved hosts, snippets and settings.

mod forward;
mod hosts;
mod sealed;
mod settings;
mod snippets;
mod target;

pub use forward::{Forward, check_unique as check_forwards};
pub use hosts::{AuthMethod, Config, Host, Protocol};
pub use settings::{
    Appearance, BLUR_DEFAULT, Contrast, DEFAULT_SECRET_FILES, Settings, TINT_DEFAULT,
    WindowControls,
};
pub use snippets::{Snippet, Snippets};
pub use target::parse_target;

/// `path` with a leading `~/` turned into the home folder, as people type key and socket paths.
pub fn expand_home(path: &str) -> std::path::PathBuf {
    match (path.strip_prefix("~/"), std::env::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => path.into(),
    }
}
