//! Shared test helpers.

use std::sync::{MutexGuard, PoisonError};

/// Held by tests that change process-wide state (settings, privacy engine, secret store).
pub static GLOBALS: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub fn temp_config() -> (MutexGuard<'static, ()>, tempfile::TempDir) {
    let guard = GLOBALS.lock().unwrap_or_else(PoisonError::into_inner);
    let dir = tempfile::tempdir().unwrap();
    // SAFETY: tests touching the environment hold GLOBALS, nothing else reads it meanwhile.
    unsafe { std::env::set_var("WIZ_CONFIG_DIR", dir.path()) };
    (guard, dir)
}

/// Keep secrets in an unlocked secrets file in the test's config folder, holding the
/// folder's data key, so hosts and snippets can be read and saved without the Keychain.
pub fn open_secrets() -> wiz_core::secrets::DataKey {
    use wiz_core::secrets::{self, DataKey, Store};
    secrets::set_store(Store::File);
    secrets::unlock("masterpass1").expect("a new or test secrets file");
    DataKey::load(&wiz_core::config_dir().expect("set by the test")).expect("a test folder")
}
