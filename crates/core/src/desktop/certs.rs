//! Remembered RDP server certificates. Most RDP servers present a certificate no authority
//! signed, so Wiz asks on first contact, like for an SSH host key, and from then on only
//! accepts the same certificate. The file (`rdp_certificates`) keeps `DataKey::host_tag`s
//! in place of server names.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::Engine;
use base64::engine::general_purpose::STANDARD_NO_PAD;
use sha2::{Digest, Sha256};

use crate::hostkey::TrustPrompt;
use crate::secrets::DataKey;
use crate::{Error, Result};

#[derive(Clone)]
pub struct CertVerifier {
    pub path: PathBuf,
    pub prompt: Arc<dyn TrustPrompt>,
    /// Turns server names into the tags the file keeps.
    pub names: DataKey,
}

impl CertVerifier {
    pub fn default_path() -> Result<PathBuf> {
        Ok(crate::config_dir()?.join("rdp_certificates"))
    }

    /// Ok if `der` is the certificate remembered for the server, or one the user agrees to
    /// trust (a new server) or to replace the remembered one with.
    pub fn verify(&self, host: &str, port: u16, der: &[u8]) -> Result<()> {
        Self::take_in_legacy(&self.path, &self.names)?;
        let fingerprint = fingerprint(der);
        let name = self.names.host_tag(host, port);
        let text = match std::fs::read_to_string(&self.path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e.into()),
        };
        let known = text
            .lines()
            .find_map(|l| l.split_once(' ').filter(|(n, _)| *n == name))
            .map(|(_, fp)| fp);
        let trusted = match known {
            Some(fp) if fp == fingerprint => return Ok(()),
            Some(previous) => self
                .prompt
                .replace_changed_host(host, port, previous, &fingerprint),
            None => self.prompt.trust_new_host(host, port, &fingerprint),
        };
        if !trusted {
            return Err(Error::CertificateRejected {
                host: host.into(),
                port,
                fingerprint,
            });
        }
        let mut kept: String = text
            .lines()
            .filter(|l| l.split_once(' ').is_none_or(|(n, _)| n != name))
            .flat_map(|l| [l, "\n"])
            .collect();
        kept.push_str(&format!("{name} {fingerprint}\n"));
        crate::write_private(&self.path, kept.as_bytes())
    }

    /// Move the entries of the plaintext `rdp_known_hosts` beside `path` (Wiz before host tags)
    /// into it, each `[host]:port` replaced by its tag, then remove that file.
    pub fn take_in_legacy(path: &Path, names: &DataKey) -> Result<()> {
        let legacy = path.with_file_name("rdp_known_hosts");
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
        for line in text.lines() {
            let Some((name, fp)) = line.split_once(' ') else {
                continue;
            };
            let Some((host, port)) = name.strip_prefix('[').and_then(|n| n.split_once("]:")) else {
                continue;
            };
            let Ok(port) = port.parse() else {
                continue;
            };
            out.push_str(&format!("{} {fp}\n", names.host_tag(host, port)));
        }
        crate::write_private(path, out.as_bytes())?;
        std::fs::remove_file(legacy)?;
        Ok(())
    }
}

/// `SHA256:` and the base64 of the certificate's hash, the way SSH shows host keys.
fn fingerprint(der: &[u8]) -> String {
    format!("SHA256:{}", STANDARD_NO_PAD.encode(Sha256::digest(der)))
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    /// Answers with `trust`, and records what it was asked.
    struct Ask {
        trust: bool,
        asked: Mutex<Vec<String>>,
    }

    impl TrustPrompt for Ask {
        fn trust_new_host(&self, _: &str, _: u16, fingerprint: &str) -> bool {
            self.asked
                .lock()
                .unwrap()
                .push(format!("new {fingerprint}"));
            self.trust
        }
        fn replace_changed_host(&self, _: &str, _: u16, previous: &str, fp: &str) -> bool {
            self.asked
                .lock()
                .unwrap()
                .push(format!("changed {previous} {fp}"));
            self.trust
        }
    }

    /// One key for all tests, so verifiers made apart read each other's files.
    fn names() -> DataKey {
        static NAMES: std::sync::OnceLock<DataKey> = std::sync::OnceLock::new();
        NAMES.get_or_init(|| DataKey::generate().unwrap()).clone()
    }

    fn verifier(dir: &Path, trust: bool) -> (CertVerifier, Arc<Ask>) {
        let ask = Arc::new(Ask {
            trust,
            asked: Mutex::default(),
        });
        let v = CertVerifier {
            path: dir.join("rdp_certificates"),
            prompt: ask.clone(),
            names: names(),
        };
        (v, ask)
    }

    #[test]
    fn a_trusted_certificate_is_remembered_and_not_asked_again() {
        let dir = tempfile::tempdir().unwrap();
        let (v, ask) = verifier(dir.path(), true);
        v.verify("win.example", 3389, b"cert one").unwrap();
        v.verify("win.example", 3389, b"cert one").unwrap();
        assert_eq!(ask.asked.lock().unwrap().len(), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&v.path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn a_refused_certificate_is_an_error_and_not_remembered() {
        let dir = tempfile::tempdir().unwrap();
        let (v, _) = verifier(dir.path(), false);
        let e = v.verify("win.example", 3389, b"cert one").unwrap_err();
        assert!(matches!(e, Error::CertificateRejected { port: 3389, .. }));
        assert!(!v.path.exists());
    }

    #[test]
    fn a_changed_certificate_asks_with_both_and_replaces_only_that_server() {
        let dir = tempfile::tempdir().unwrap();
        let (v, ask) = verifier(dir.path(), true);
        v.verify("win.example", 3389, b"cert one").unwrap();
        v.verify("other.example", 3389, b"cert other").unwrap();
        v.verify("win.example", 3389, b"cert two").unwrap();
        let asked = ask.asked.lock().unwrap().clone();
        assert_eq!(
            asked[2],
            format!(
                "changed {} {}",
                fingerprint(b"cert one"),
                fingerprint(b"cert two")
            )
        );
        let text = std::fs::read_to_string(&v.path).unwrap();
        assert_eq!(text.lines().count(), 2);
        assert!(text.contains(&fingerprint(b"cert other")));
        assert!(text.contains(&fingerprint(b"cert two")));

        let (refuse, _) = verifier(dir.path(), false);
        assert!(refuse.verify("win.example", 3389, b"cert three").is_err());
        assert!(
            std::fs::read_to_string(&v.path)
                .unwrap()
                .contains(&fingerprint(b"cert two"))
        );
    }

    #[test]
    fn the_port_tells_servers_apart() {
        let dir = tempfile::tempdir().unwrap();
        let (v, ask) = verifier(dir.path(), true);
        v.verify("win.example", 3389, b"cert one").unwrap();
        v.verify("win.example", 3390, b"cert one").unwrap();
        assert_eq!(ask.asked.lock().unwrap().len(), 2);
    }

    #[test]
    fn plaintext_certificates_are_taken_in_as_tags() {
        let dir = tempfile::tempdir().unwrap();
        let legacy = dir.path().join("rdp_known_hosts");
        let line = format!("[win.example]:3389 {}\n", fingerprint(b"cert one"));
        std::fs::write(&legacy, line).unwrap();
        let (v, ask) = verifier(dir.path(), false);
        v.verify("win.example", 3389, b"cert one").unwrap();
        assert!(ask.asked.lock().unwrap().is_empty());
        assert!(!legacy.exists());
        assert!(
            !std::fs::read_to_string(&v.path)
                .unwrap()
                .contains("example")
        );
    }
}
