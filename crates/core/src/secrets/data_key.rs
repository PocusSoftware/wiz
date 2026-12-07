//! The key that encrypts the host list, snippets and restore file, and that stands in for host
//! names in the known hosts files. It lives in the secret store like a password, under a
//! random id that every file it encrypts names, so each config folder finds its own key.

use std::path::Path;
use std::sync::Mutex;

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use zeroize::Zeroizing;

use super::{Kind, NONCE_LEN, Secret, random};
use crate::{Error, Result, locked};

const MAGIC: &[u8] = b"WIZ1";
const ID_LEN: usize = 16;
const HEADER_LEN: usize = MAGIC.len() + ID_LEN;
/// Files in the config folder encrypted with the key. Their headers name the key they need.
const FILES: &[&str] = &["hosts.enc", "snippets.enc", "restore.enc"];

/// Held while a key is looked up or created, so two loads at once can't make two keys.
static LOAD: Mutex<()> = Mutex::new(());
/// The key last loaded, for code that has no other way to reach it (saving a snippet).
static CURRENT: Mutex<Option<DataKey>> = Mutex::new(None);

#[derive(Clone)]
pub struct DataKey {
    id: [u8; ID_LEN],
    /// The 256-bit key, base64, sealed in memory.
    key: Secret,
}

impl std::fmt::Debug for DataKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DataKey(..)")
    }
}

impl DataKey {
    /// A new random key, not stored anywhere yet.
    pub fn generate() -> Result<Self> {
        let raw = Zeroizing::new(random::<32>()?);
        Ok(Self {
            id: random()?,
            key: Secret::new(&Zeroizing::new(B64.encode(raw.as_ref())))?,
        })
    }

    /// The key of the config folder `dir`: the one its encrypted files name, or a new one
    /// when there are none yet. A file whose key the secret store doesn't have is an error,
    /// never a reason to make another key: that would leave the file unreadable for good.
    pub fn load(dir: &Path) -> Result<Self> {
        let _guard = locked(&LOAD);
        let mut ids = Vec::new();
        for name in FILES {
            match std::fs::read(dir.join(name)) {
                Ok(data) => ids.push(
                    file_id(&data)
                        .ok_or_else(|| Error::Config(format!("{name} is not a Wiz file")))?,
                ),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
        }
        let key = match ids.first() {
            Some(id) => {
                if ids.iter().any(|i| i != id) {
                    return Err(Error::Config(
                        "the encrypted files need different keys".into(),
                    ));
                }
                let account = hex(id);
                let key = match super::get(Kind::DataKey, &account)? {
                    Some(key) => key,
                    None => from_other_store(&account)?.ok_or_else(|| {
                        Error::Config(format!(
                            "the key to the encrypted hosts is not in the {}",
                            super::store().label()
                        ))
                    })?,
                };
                let key = Self { id: *id, key };
                key.raw()?;
                key
            }
            None => {
                let key = Self::generate()?;
                super::set(Kind::DataKey, &key.account(), &key.key.reveal())?;
                // Read back, so a store that didn't keep it fails before anything is
                // encrypted with it.
                match super::get(Kind::DataKey, &key.account())? {
                    Some(s) if *s.reveal() == *key.key.reveal() => key,
                    _ => {
                        return Err(Error::Config(
                            "the new key could not be stored, nothing was encrypted".into(),
                        ));
                    }
                }
            }
        };
        *locked(&CURRENT) = Some(key.clone());
        Ok(key)
    }

    /// The key `load` found last. `Error::Locked` before that.
    pub fn current() -> Result<Self> {
        locked(&CURRENT).clone().ok_or(Error::Locked)
    }

    /// The secret store account it is kept under.
    pub fn account(&self) -> String {
        hex(&self.id)
    }

    fn raw(&self) -> Result<Zeroizing<Vec<u8>>> {
        let raw = Zeroizing::new(
            B64.decode(self.key.reveal().as_bytes())
                .map_err(|_| Error::Config("the stored key is damaged".into()))?,
        );
        if raw.len() != 32 {
            return Err(Error::Config("the stored key is damaged".into()));
        }
        Ok(raw)
    }

    /// HMAC-SHA256 of `msg` under a key derived for `purpose`, so the file key and the host
    /// name key are never the same.
    fn mac(&self, purpose: &[u8], msg: &[u8]) -> Zeroizing<[u8; 32]> {
        let raw = self.raw().expect("checked when the key was loaded or made");
        let mut sub = <Hmac<Sha256> as KeyInit>::new_from_slice(&raw).expect("any key length");
        sub.update(purpose);
        let sub = Zeroizing::new(sub.finalize().into_bytes());
        let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(&sub).expect("any key length");
        mac.update(msg);
        Zeroizing::new(mac.finalize().into_bytes().into())
    }

    fn cipher(&self) -> Aes256Gcm {
        let key = self.mac(b"wiz files", b"");
        Aes256Gcm::new_from_slice(key.as_ref()).expect("32-byte key")
    }

    /// `plain` encrypted as the file `name`, behind a header naming this key. The header and
    /// name are authenticated too, so one file can't be passed off as another.
    pub fn seal(&self, name: &str, plain: &[u8]) -> Result<Vec<u8>> {
        let mut out = [MAGIC, &self.id].concat();
        let nonce_bytes = random::<NONCE_LEN>()?;
        let nonce = Nonce::try_from(&nonce_bytes[..]).expect("12-byte nonce");
        let ct = self
            .cipher()
            .encrypt(
                &nonce,
                Payload {
                    msg: plain,
                    aad: &aad(&out, name),
                },
            )
            .map_err(|_| Error::Config("encryption failed".into()))?;
        out.extend_from_slice(&nonce_bytes);
        out.extend_from_slice(&ct);
        Ok(out)
    }

    /// The plain text of the file `name`, sealed by `seal`.
    pub fn open(&self, name: &str, data: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        let id = file_id(data).ok_or_else(|| Error::Config(format!("{name} is not a Wiz file")))?;
        if id != self.id {
            return Err(Error::Config(format!(
                "{name} was encrypted with another key"
            )));
        }
        let rest = &data[HEADER_LEN..];
        if rest.len() < NONCE_LEN {
            return Err(Error::Config(format!("{name} is damaged")));
        }
        let (n, ct) = rest.split_at(NONCE_LEN);
        let nonce = Nonce::try_from(n).expect("12-byte nonce");
        self.cipher()
            .decrypt(
                &nonce,
                Payload {
                    msg: ct,
                    aad: &aad(&data[..HEADER_LEN], name),
                },
            )
            .map(Zeroizing::new)
            .map_err(|_| Error::Config(format!("{name} could not be decrypted (damaged?)")))
    }

    /// What the known hosts files keep in place of `host` and `port`: an HMAC under this key,
    /// so they don't list who was contacted, and can't be guessed back without the key.
    pub fn host_tag(&self, host: &str, port: u16) -> String {
        hex(self
            .mac(b"wiz host names", format!("{host}\n{port}").as_bytes())
            .as_ref())
    }
}

/// The key from a store other than the current one, moved into the current one. It gets
/// there when the setting naming the store changed without the secrets (a switch that failed
/// half way, a reset or unreadable `settings.toml`).
fn from_other_store(account: &str) -> Result<Option<Secret>> {
    let current = super::store();
    for &other in super::STORES {
        if other == current || (other == super::Store::File && !super::file_exists()) {
            continue;
        }
        let Some(key) = super::get_in(other, Kind::DataKey, account)? else {
            continue;
        };
        super::set_in(current, Kind::DataKey, account, &key.reveal())?;
        match super::get(Kind::DataKey, account)? {
            Some(k) if *k.reveal() == *key.reveal() => {}
            _ => return Err(Error::Config("the key could not be moved back".into())),
        }
        super::delete_in(other, Kind::DataKey, account)?;
        return Ok(Some(key));
    }
    Ok(None)
}

fn aad(header: &[u8], name: &str) -> Vec<u8> {
    [header, name.as_bytes()].concat()
}

fn file_id(data: &[u8]) -> Option<[u8; ID_LEN]> {
    data.strip_prefix(MAGIC)?.get(..ID_LEN)?.try_into().ok()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sealed_files_open_only_with_their_key_and_name() {
        let key = DataKey::generate().unwrap();
        let sealed = key.seal("hosts", b"name = \"web\"").unwrap();
        assert!(!sealed.windows(3).any(|w| w == b"web"));
        assert_eq!(
            key.open("hosts", &sealed).unwrap().as_slice(),
            b"name = \"web\""
        );
        assert_ne!(
            key.seal("hosts", b"x").unwrap(),
            key.seal("hosts", b"x").unwrap()
        );

        assert!(key.open("snippets", &sealed).is_err());
        let other = DataKey::generate().unwrap();
        assert!(other.open("hosts", &sealed).is_err());
        let mut tampered = sealed.clone();
        *tampered.last_mut().unwrap() ^= 1;
        assert!(key.open("hosts", &tampered).is_err());
        assert!(key.open("hosts", b"name = \"web\"").is_err());
        assert!(key.open("hosts", &sealed[..HEADER_LEN + 4]).is_err());
    }

    #[test]
    fn host_tags_hide_the_host_and_tell_ports_apart() {
        let key = DataKey::generate().unwrap();
        let tag = key.host_tag("db.example", 22);
        assert_eq!(tag.len(), 64);
        assert!(!tag.contains("example"));
        assert_eq!(tag, key.host_tag("db.example", 22));
        assert_ne!(tag, key.host_tag("db.example", 2222));
        assert_ne!(tag, DataKey::generate().unwrap().host_tag("db.example", 22));
    }
}
