//! Open terminals kept across the restart of an update: their tabs, splits and content,
//! saved just before quitting and read back (then deleted) on the next launch.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::Result;
use crate::secrets::DataKey;

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub tabs: Vec<Tab>,
    /// Index into `tabs` of the tab that was open.
    pub active: usize,
    #[serde(default)]
    pub groups: Vec<Group>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Group {
    pub name: String,
    pub color: usize,
    pub collapsed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tab {
    pub label: String,
    /// Given with Rename.
    pub name: Option<String>,
    pub pinned: bool,
    #[serde(default)]
    pub group: Option<usize>,
    pub panes: Vec<Pane>,
    #[serde(default)]
    pub layout: Option<Layout>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    pub columns: Vec<Vec<usize>>,
    pub widths: Vec<f32>,
    pub heights: Vec<Vec<f32>>,
    pub focused: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pane {
    /// The saved host it was connected to, empty for a shell on this computer.
    pub account: String,
    /// Run instead of the login shell (`docker exec`).
    pub command: Option<String>,
    /// Scrollback and screen with colors (`Terminal::to_ansi`).
    pub content: String,
}

fn path() -> Result<PathBuf> {
    Ok(crate::config_dir()?.join("restore.enc"))
}

/// Save `snapshot` for the next launch. Terminal content can hold anything a server
/// printed, so it is encrypted with the data key.
pub fn save(snapshot: &Snapshot, key: &DataKey) -> Result<()> {
    let json = Zeroizing::new(
        serde_json::to_vec(snapshot).map_err(|e| crate::Error::Config(e.to_string()))?,
    );
    crate::write_private(&path()?, &key.seal("restore", &json)?)
}

/// The saved snapshot, once: the file is deleted whether or not it could be read, and so is
/// the plaintext `restore.json` an older Wiz left.
pub fn take(key: &DataKey) -> Option<Snapshot> {
    let path = path().ok()?;
    let _ = std::fs::remove_file(path.with_extension("json"));
    let bytes = std::fs::read(&path).ok()?;
    let _ = std::fs::remove_file(&path);
    serde_json::from_slice(&key.open("restore", &bytes).ok()?).ok()
}
