//! Host key verification against the app's own known hosts file (`host_keys`). It keeps
//! `DataKey::host_tag`s in place of host names, so it doesn't list who was contacted.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use russh::keys::{HashAlg, PublicKey, known_hosts};

use crate::secrets::DataKey;
use crate::{Error, Result};

/// Decides whether to trust a host that is not in known_hosts yet.
pub trait TrustPrompt: Send + Sync {
    /// `fingerprint` is SHA256, e.g. `SHA256:abc...`. Return true to trust and remember.
    fn trust_new_host(&self, host: &str, port: u16, fingerprint: &str) -> bool;

    /// The host presents a different key (`fingerprint`) than the one remembered
    /// (`previous`). Return true to replace it.
    fn replace_changed_host(
        &self,
        _host: &str,
        _port: u16,
        _previous: &str,
        _fingerprint: &str,
    ) -> bool {
        false
    }
}

/// Trusts nothing unknown. Safe default for headless use.
pub struct RejectUnknown;
impl TrustPrompt for RejectUnknown {
    fn trust_new_host(&self, _: &str, _: u16, _: &str) -> bool {
        false
    }
}

#[derive(Clone)]
pub struct HostKeyVerifier {
    pub known_hosts: PathBuf,
    pub prompt: Arc<dyn TrustPrompt>,
    /// Turns host names into the tags the file keeps.
    pub names: DataKey,
}

impl HostKeyVerifier {
    pub fn default_path() -> Result<PathBuf> {
        Ok(crate::config_dir()?.join("host_keys"))
    }

    /// The name russh looks up, with port 22 so it takes the tag as it is.
    fn tag(&self, host: &str, port: u16) -> String {
        self.names.host_tag(host, port)
    }

    /// Ok if the key is known and matches, or unknown and the user trusts it.
    /// A changed key is an error unless the user agrees to replace the remembered one.
    pub fn verify(&self, host: &str, port: u16, key: &PublicKey) -> Result<()> {
        Self::take_in_legacy(&self.known_hosts, &self.names)?;
        let tag = self.tag(host, port);
        match known_hosts::check_known_hosts_path(&tag, 22, key, &self.known_hosts) {
            Ok(true) => Ok(()),
            Ok(false) => {
                let fp = key.fingerprint(HashAlg::Sha256).to_string();
                if self.prompt.trust_new_host(host, port, &fp) {
                    self.learn(host, port, key)
                } else {
                    Err(Error::HostKeyRejected {
                        host: host.into(),
                        port,
                        fingerprint: fp,
                    })
                }
            }
            Err(russh::keys::Error::KeyChanged { line }) => {
                let fp = key.fingerprint(HashAlg::Sha256).to_string();
                let previous = known_hosts::known_host_keys_path(&tag, 22, &self.known_hosts)?
                    .into_iter()
                    .find(|(l, _)| *l == line)
                    .map(|(_, k)| k.fingerprint(HashAlg::Sha256).to_string())
                    .unwrap_or_default();
                if !self.prompt.replace_changed_host(host, port, &previous, &fp) {
                    return Err(Error::HostKeyChanged {
                        host: host.into(),
                        port,
                        line,
                    });
                }
                self.remove_line(line)?;
                self.learn(host, port, key)
            }
            Err(e) => Err(e.into()),
        }
    }

    /// The keys among `keys` of an algorithm with no remembered key for the host yet. A key
    /// already known, or a different key for a known algorithm, is left out.
    pub fn unknown(&self, host: &str, port: u16, keys: Vec<PublicKey>) -> Vec<PublicKey> {
        let tag = self.tag(host, port);
        keys.into_iter()
            .filter(|k| {
                matches!(
                    known_hosts::check_known_hosts_path(&tag, 22, k, &self.known_hosts),
                    Ok(false)
                )
            })
            .collect()
    }

    /// Remember `keys` the server proved it holds. Checked again first, so a parallel
    /// connection to the same host doesn't add them twice.
    pub fn learn_proven(&self, host: &str, port: u16, keys: Vec<PublicKey>) -> Result<()> {
        Self::take_in_legacy(&self.known_hosts, &self.names)?;
        for k in self.unknown(host, port, keys) {
            self.learn(host, port, &k)?;
        }
        Ok(())
    }

    /// Remember `key` for the host, in an owner-only file (russh creates it world-readable).
    fn learn(&self, host: &str, port: u16, key: &PublicKey) -> Result<()> {
        known_hosts::learn_known_hosts_path(&self.tag(host, port), 22, key, &self.known_hosts)?;
        #[cfg(unix)]
        std::fs::set_permissions(
            &self.known_hosts,
            std::os::unix::fs::PermissionsExt::from_mode(0o600),
        )?;
        Ok(())
    }

    /// Drop the 1-based `line` of known_hosts, counted the way russh counts it: comment
    /// lines don't count, so with comments the plain line number would hit another host.
    fn remove_line(&self, line: usize) -> Result<()> {
        let text = std::fs::read_to_string(&self.known_hosts)?;
        let mut n = 0;
        let kept: String = text
            .split_inclusive('\n')
            .filter(|l| {
                if l.starts_with('#') {
                    return true;
                }
                n += 1;
                n != line
            })
            .collect();
        crate::write_private(&self.known_hosts, kept.as_bytes())
    }

    /// Move the entries of the plaintext `known_hosts` beside `path` (Wiz before host tags) into
    /// it, each name replaced by its tag, then remove that file. Hashed names (`|1|`) can't be
    /// turned back into hosts and are dropped: those hosts are asked about again.
    pub fn take_in_legacy(path: &Path, names: &DataKey) -> Result<()> {
        let legacy = path.with_file_name("known_hosts");
        if legacy == path {
            return Ok(());
        }
        let text = match std::fs::read_to_string(&legacy) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        let mut out = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e.into()),
        };
        for line in text.lines().filter(|l| !l.starts_with('#')) {
            let Some((hosts, rest)) = line.split_once(' ') else {
                continue;
            };
            let tags: Vec<String> = hosts
                .split(',')
                .filter_map(|h| {
                    let (host, port) = match h.strip_prefix('[').and_then(|h| h.split_once("]:")) {
                        Some((host, port)) => (host, port.parse().ok()?),
                        None if h.starts_with('|') => return None,
                        None => (h, 22),
                    };
                    Some(names.host_tag(host, port))
                })
                .collect();
            if !tags.is_empty() {
                out.push_str(&format!("{} {rest}\n", tags.join(",")));
            }
        }
        crate::write_private(path, out.as_bytes())?;
        std::fs::remove_file(legacy)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use russh::keys::PublicKey;

    use super::*;

    const OLD: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIATKfzAVZWdpymfMMyAiA5xW1xvcBk/YozBypJWkgcYF";
    const RSA: &str = "ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAAAgQDnSiLCVJqHnzK4G+PwM8mB8kervkVqIbKYQRBTbSWOfWL6CbjB82qac05p3X8jJOnbcgISzmp71YcwRdJu7lMVr+4l/NMNadl1JWY9+VH+1Ryohj/XMiY63o3tZMQgwL3fpvUV8kk2Ru8PKaNj+LyTL0EVuD0CFdYnPCfRqZi4fw==";
    const NEW: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAICkaoUjGg2CaG300B1xs1rNSxHnhuRp64WA9JOvEdD7W";

    struct Replace(bool);
    impl TrustPrompt for Replace {
        fn trust_new_host(&self, _: &str, _: u16, _: &str) -> bool {
            false
        }
        fn replace_changed_host(&self, _: &str, _: u16, previous: &str, fingerprint: &str) -> bool {
            // The prompt can show both keys side by side.
            let fp = |k: &str| {
                PublicKey::from_openssh(k)
                    .unwrap()
                    .fingerprint(HashAlg::Sha256)
                    .to_string()
            };
            assert_eq!(
                (previous, fingerprint),
                (fp(OLD).as_str(), fp(NEW).as_str())
            );
            self.0
        }
    }

    /// One key for all tests, so verifiers made apart read each other's files.
    fn names() -> DataKey {
        static NAMES: std::sync::OnceLock<DataKey> = std::sync::OnceLock::new();
        NAMES.get_or_init(|| DataKey::generate().unwrap()).clone()
    }

    fn tag(host: &str) -> String {
        names().host_tag(host, 22)
    }

    fn verifier(dir: &Path, replace: bool) -> HostKeyVerifier {
        let known_hosts = dir.join("host_keys");
        // The comment shifts russh's line numbers against the file's.
        std::fs::write(
            &known_hosts,
            format!(
                "# note\n{} {NEW}\n{} {OLD}\n",
                tag("other.example"),
                tag("h.example")
            ),
        )
        .unwrap();
        HostKeyVerifier {
            known_hosts,
            prompt: Arc::new(Replace(replace)),
            names: names(),
        }
    }

    #[test]
    fn changed_key_is_refused_unless_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let key = PublicKey::from_openssh(NEW).unwrap();
        let v = verifier(dir.path(), false);
        assert!(matches!(
            v.verify("h.example", 22, &key),
            Err(Error::HostKeyChanged { line: 2, .. })
        ));

        let v = verifier(dir.path(), true);
        v.verify("h.example", 22, &key).unwrap();
        let text = std::fs::read_to_string(&v.known_hosts).unwrap();
        assert!(text.starts_with(&format!("# note\n{} {NEW}\n", tag("other.example"))));
        assert!(!text.contains(OLD.split(' ').nth(1).unwrap()));
        // The new key is now the remembered one, no prompt needed.
        verifier_check(&v, &key);
    }

    fn verifier_check(v: &HostKeyVerifier, key: &PublicKey) {
        let strict = HostKeyVerifier {
            known_hosts: v.known_hosts.clone(),
            prompt: Arc::new(RejectUnknown),
            names: names(),
        };
        strict.verify("h.example", 22, key).unwrap();
    }

    #[test]
    fn new_host_is_remembered_owner_only() {
        struct Trust;
        impl TrustPrompt for Trust {
            fn trust_new_host(&self, _: &str, _: u16, _: &str) -> bool {
                true
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let v = HostKeyVerifier {
            known_hosts: dir.path().join("host_keys"),
            prompt: Arc::new(Trust),
            names: names(),
        };
        let key = PublicKey::from_openssh(NEW).unwrap();
        v.verify("h.example", 22, &key).unwrap();
        verifier_check(&v, &key);
        let text = std::fs::read_to_string(&v.known_hosts).unwrap();
        assert!(text.trim_start().starts_with(&tag("h.example")) && !text.contains("example"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&v.known_hosts)
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn only_keys_of_new_algorithms_are_unknown() {
        let dir = tempfile::tempdir().unwrap();
        let v = verifier(dir.path(), false);
        let old = PublicKey::from_openssh(OLD).unwrap();
        let other_ed25519 = PublicKey::from_openssh(NEW).unwrap();
        let rsa = PublicKey::from_openssh(RSA).unwrap();
        // Known: left out. Same algorithm but another key: left out, never a quiet replacement.
        let unknown = v.unknown("h.example", 22, vec![old, other_ed25519, rsa.clone()]);
        assert_eq!(unknown, std::slice::from_ref(&rsa));
        v.learn_proven("h.example", 22, unknown).unwrap();
        assert!(v.unknown("h.example", 22, vec![rsa]).is_empty());
    }

    #[test]
    fn plaintext_known_hosts_are_taken_in_as_tags() {
        let dir = tempfile::tempdir().unwrap();
        let legacy = dir.path().join("known_hosts");
        std::fs::write(
            &legacy,
            format!("# note\nh.example,[p.example]:2222 {NEW}\n|1|c2FsdA==|aGFzaA== {OLD}\n"),
        )
        .unwrap();
        let v = HostKeyVerifier {
            known_hosts: dir.path().join("host_keys"),
            prompt: Arc::new(RejectUnknown),
            names: names(),
        };
        let key = PublicKey::from_openssh(NEW).unwrap();
        v.verify("h.example", 22, &key).unwrap();
        v.verify("p.example", 2222, &key).unwrap();
        assert!(v.verify("p.example", 22, &key).is_err());
        assert!(!legacy.exists());
        let text = std::fs::read_to_string(&v.known_hosts).unwrap();
        assert!(!text.contains("example") && !text.contains("|1|"));
        assert_eq!(text.lines().count(), 1);
    }
}
