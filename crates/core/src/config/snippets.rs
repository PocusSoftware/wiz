//! Saved snippets (`snippets.enc`, encrypted with the data key): named commands to paste
//! into a terminal.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::Result;
use crate::secrets::DataKey;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snippet {
    pub name: String,
    pub command: String,
}

impl Snippet {
    /// Check the fields a user typed.
    pub fn validate(&self) -> std::result::Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("Name is required.".into());
        }
        if self.name.chars().count() > 64 || self.name.chars().any(char::is_control) {
            return Err("Name must be 64 characters or fewer, on one line.".into());
        }
        if self.command.trim().is_empty() {
            return Err("Command is required.".into());
        }
        // A control character other than a newline or tab would be sent to the shell as a
        // keystroke (Ctrl+C, Escape) instead of being typed.
        if self
            .command
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\t')
        {
            return Err("Command can't contain control characters.".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Snippets {
    #[serde(default, rename = "snippet")]
    pub items: Vec<Snippet>,
}

impl Snippets {
    pub fn load_current() -> Result<Self> {
        Self::load(&Self::default_path()?, &DataKey::current()?)
    }

    pub fn save_current(&self) -> Result<()> {
        self.save(&Self::default_path()?, &DataKey::current()?)
    }

    pub fn put(
        &mut self,
        index: Option<usize>,
        name: &str,
        command: &str,
    ) -> std::result::Result<(), String> {
        let snippet = Snippet {
            name: name.trim().into(),
            command: command.trim().into(),
        };
        snippet.validate()?;
        match index.and_then(|i| self.items.get_mut(i)) {
            Some(slot) => *slot = snippet,
            None => self.items.push(snippet),
        }
        Ok(())
    }

    pub fn default_path() -> Result<PathBuf> {
        Ok(crate::config_dir()?.join("snippets.enc"))
    }

    /// The snippets encrypted with `key`, taking in a plaintext `snippets.toml` beside it.
    pub fn load(path: &Path, key: &DataKey) -> Result<Self> {
        super::sealed::load(path, "snippets", key, |list: &mut Self, old: Self| {
            for s in old.items {
                if !list.items.contains(&s) {
                    list.items.push(s);
                }
            }
        })
    }

    pub fn save(&self, path: &Path, key: &DataKey) -> Result<()> {
        super::sealed::save(path, "snippets", key, self)
    }
}
