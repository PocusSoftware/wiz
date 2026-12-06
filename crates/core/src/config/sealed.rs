//! Config files encrypted with the data key, and the one-time move from the plaintext files
//! they replace (`hosts.toml` for `hosts.enc`).

use std::path::Path;

use serde::Serialize;
use serde::de::DeserializeOwned;
use zeroize::Zeroizing;

use crate::secrets::DataKey;
use crate::{Error, Result};

/// Read the file `name` at `path`. The first time, the plaintext file next to it is taken in
/// with `merge` (all of it when there is no encrypted file yet), the result written and read
/// back, and only then the plaintext file and its leftovers removed. A missing file is
/// written empty, which ties the key to this folder.
pub(super) fn load<T: Default + Serialize + DeserializeOwned>(
    path: &Path,
    name: &str,
    key: &DataKey,
    merge: impl FnOnce(&mut T, T),
) -> Result<T> {
    let current = read(path, name, key)?;
    let legacy = path.with_extension("toml");
    let old: Option<T> = match std::fs::read_to_string(&legacy) {
        Ok(s) => Some(toml::from_str(&s).map_err(|e| Error::Config(e.to_string()))?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    let value = match (current, old) {
        (Some(value), None) => return Ok(value),
        (current, old) => {
            let mut value = current.unwrap_or_default();
            if let Some(old) = old {
                merge(&mut value, old);
            }
            value
        }
    };
    save(path, name, key, &value)?;
    let back: Option<T> = read(path, name, key)?;
    if back.as_ref().map(text).transpose()? != Some(text(&value)?) {
        return Err(Error::Config(format!("{name} could not be read back")));
    }
    for leftover in [
        legacy.clone(),
        legacy.with_extension("toml.tmp"),
        legacy.with_extension("toml.bak"),
    ] {
        match std::fs::remove_file(leftover) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
    }
    Ok(value)
}

pub(super) fn save<T: Serialize>(path: &Path, name: &str, key: &DataKey, value: &T) -> Result<()> {
    crate::write_private(path, &key.seal(name, text(value)?.as_bytes())?)
}

fn read<T: DeserializeOwned>(path: &Path, name: &str, key: &DataKey) -> Result<Option<T>> {
    let data = match std::fs::read(path) {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let plain = key.open(name, &data)?;
    let s = std::str::from_utf8(&plain).map_err(|_| Error::Config(format!("{name} is damaged")))?;
    toml::from_str(s)
        .map(Some)
        .map_err(|e| Error::Config(e.to_string()))
}

fn text<T: Serialize>(value: &T) -> Result<Zeroizing<String>> {
    toml::to_string_pretty(value)
        .map(Zeroizing::new)
        .map_err(|e| Error::Config(e.to_string()))
}
