//! Saved hosts (`hosts.enc`, encrypted with the data key): who to connect to and how, never
//! the secrets themselves.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::Forward;
use crate::Result;
use crate::secrets::DataKey;

/// How a host authenticates. Secrets never live here, only in the secret store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AuthMethod {
    /// Password stored in the secret store under this host's account.
    Password,
    /// Private key file. Passphrase (if any) stored in the secret store.
    Key { path: PathBuf },
    /// Keys held by an ssh-agent (1Password, Secretive, a YubiKey, `ssh-add`).
    Agent,
}

/// What a host is reached with.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    /// A shell (and files, desktops, containers) over SSH.
    #[default]
    Ssh,
    /// A Windows (or xrdp) desktop over RDP.
    Rdp,
}

impl Protocol {
    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "serde's skip_serializing_if passes a reference"
    )]
    fn is_ssh(&self) -> bool {
        *self == Self::Ssh
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Host {
    pub name: String,
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    pub user: String,
    #[serde(default, skip_serializing_if = "Protocol::is_ssh")]
    pub protocol: Protocol,
    /// Windows domain an RDP login belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    /// Folder the host is listed under on the hosts page. `None` is ungrouped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// Listed at the top of the hosts page.
    #[serde(default, skip_serializing_if = "is_false")]
    pub pinned: bool,
    /// Account (`user@host:port`) of the saved host to connect through, like `ssh -J`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jump: Option<String>,
    /// Logo of the operating system found on the last connect (see `os::parse`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os: Option<String>,
    /// Logo picked in the host form, shown instead of the detected one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logo: Option<String>,
    /// Free-form labels, searchable on the hosts page.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_color: Option<usize>,
    /// Typed into the login shell once it opens, like a snippet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub startup: Option<String>,
    /// Lets programs on the server use the local ssh-agent's keys, like `ssh -A`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub forward_agent: bool,
    /// Shows graphical programs from the server on the local X server, like `ssh -X`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub forward_x11: bool,
    /// Started whenever the host is connected, stopped with its connection.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forwards: Vec<Forward>,
    // Last: it serializes as a table, and TOML wants plain values before tables.
    pub auth: AuthMethod,
}

fn default_port() -> u16 {
    22
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if passes a reference"
)]
fn is_false(b: &bool) -> bool {
    !*b
}

impl Host {
    pub fn new(
        name: impl Into<String>,
        address: impl Into<String>,
        port: u16,
        user: impl Into<String>,
        auth: AuthMethod,
    ) -> Self {
        Self {
            name: name.into(),
            host: address.into(),
            port,
            user: user.into(),
            group: None,
            pinned: false,
            jump: None,
            os: None,
            logo: None,
            tags: Vec::new(),
            tab_color: None,
            startup: None,
            forward_agent: false,
            forward_x11: false,
            forwards: Vec::new(),
            protocol: Protocol::Ssh,
            domain: None,
            auth,
        }
    }

    /// Keychain account string, unique per user@host:port.
    pub fn account(&self) -> String {
        format!("{}@{}:{}", self.user, self.host, self.port)
    }

    /// Check the fields a user typed. Messages never repeat the values, since the form
    /// may be showing them masked.
    pub fn validate(&self) -> std::result::Result<(), String> {
        if self.name.chars().count() > 64 {
            return Err("Name must be 64 characters or fewer.".into());
        }
        if self.name.chars().any(char::is_control) {
            return Err("Name can't contain control characters.".into());
        }
        if self.host.is_empty() {
            return Err("Host is required.".into());
        }
        if !valid_host(&self.host) {
            return Err(
                "Host must be a hostname or IP address, without user, port or scheme.".into(),
            );
        }
        if self.user.is_empty() {
            return Err("User is required.".into());
        }
        if self.port == 0 {
            return Err("Port must be 1-65535.".into());
        }
        if let Some(g) = &self.group
            && (g.chars().count() > 40 || g.chars().any(char::is_control))
        {
            return Err("Folder must be 40 characters or fewer.".into());
        }
        match self.protocol {
            Protocol::Ssh => self.validate_ssh(),
            Protocol::Rdp => self.validate_rdp(),
        }
    }

    /// The rest of `validate` for an SSH host, whose user reaches ssh and rsync command lines.
    fn validate_ssh(&self) -> std::result::Result<(), String> {
        if self.domain.is_some() {
            return Err("Domain is only for RDP hosts.".into());
        }
        if self.user.len() > 64
            || self
                .user
                .chars()
                .any(|c| c.is_whitespace() || c.is_control() || "@:/".contains(c))
        {
            return Err("User can't contain spaces, @, : or /.".into());
        }
        // ssh and rsync would read `-oProxyCommand=...@host` as an option.
        if self.user.starts_with('-') {
            return Err("User can't start with -.".into());
        }
        if let Some(cmd) = &self.startup
            && (cmd.chars().count() > 1000 || cmd.chars().any(char::is_control))
        {
            return Err("Startup command must be one line of 1000 characters or fewer.".into());
        }
        super::check_forwards(&self.forwards)?;
        Ok(())
    }

    /// The rest of `validate` for an RDP host. Windows names allow spaces, `@` (an email
    /// address) and `\` (`DOMAIN\user`), and nothing here reaches a shell.
    fn validate_rdp(&self) -> std::result::Result<(), String> {
        if self.user.chars().count() > 256
            || self.user.chars().any(char::is_control)
            || self.user.trim() != self.user
        {
            return Err(
                "User must be 256 characters or fewer, without spaces at either end.".into(),
            );
        }
        if let Some(d) = &self.domain
            && (d.is_empty()
                || d.len() > 255
                || !d
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || ".-_".contains(c)))
        {
            return Err("Domain can only hold letters, digits, dots, - and _.".into());
        }
        if self.auth != AuthMethod::Password {
            return Err("RDP hosts log in with a password.".into());
        }
        if self.forward_agent
            || self.forward_x11
            || !self.forwards.is_empty()
            || self.startup.is_some()
        {
            return Err(
                "Agent and X11 forwarding, port forwards and startup commands are only for SSH hosts."
                    .into(),
            );
        }
        Ok(())
    }
}

/// An IPv4/IPv6 address or a DNS name (letters, digits, `-` and `_`, dot separated).
pub(super) fn valid_host(h: &str) -> bool {
    if h.parse::<std::net::IpAddr>().is_ok() {
        return true;
    }
    if h.len() > 253 {
        return false;
    }
    let h = h.strip_suffix('.').unwrap_or(h);
    // An all-digit last label is a mistyped IP (1.2.3, 999.1.1.1), not a name.
    let numeric_tld = h
        .rsplit('.')
        .next()
        .is_some_and(|l| !l.is_empty() && l.chars().all(|c| c.is_ascii_digit()));
    !h.is_empty()
        && !numeric_tld
        && h.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        })
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Config {
    #[serde(default, rename = "host")]
    pub hosts: Vec<Host>,
}

/// Most jump hosts in a row before the target.
pub const MAX_JUMPS: usize = 5;

impl Config {
    pub fn host_index(&self, account: &str) -> Option<usize> {
        self.hosts.iter().position(|h| h.account() == account)
    }

    pub fn host(&self, account: &str) -> Option<&Host> {
        self.host_index(account).map(|ix| &self.hosts[ix])
    }

    /// Point the hosts that go through `old` (an account) at `new`, after its user, host or
    /// port changed.
    pub fn retarget_jumps(&mut self, old: &str, new: &str) {
        for h in &mut self.hosts {
            if h.jump.as_deref() == Some(old) {
                h.jump = Some(new.into());
            }
        }
    }

    /// The saved hosts `host` connects through, the first one to dial first. Fails when a
    /// jump host is gone, the chain loops back, or it is longer than `MAX_JUMPS`.
    pub fn jump_chain(&self, host: &Host) -> std::result::Result<Vec<Host>, String> {
        let mut chain: Vec<Host> = Vec::new();
        let mut next = host.jump.as_deref();
        while let Some(account) = next {
            let Some(hop) = self.host(account) else {
                return Err("The jump host is no longer saved.".into());
            };
            if hop.protocol != Protocol::Ssh {
                return Err("The jump host must be an SSH host.".into());
            }
            if account == host.account() || chain.iter().any(|h| h.account() == account) {
                return Err("The jump hosts go round in a circle.".into());
            }
            if chain.len() == MAX_JUMPS {
                return Err(format!("At most {MAX_JUMPS} jump hosts in a row."));
            }
            next = hop.jump.as_deref();
            chain.push(hop.clone());
        }
        chain.reverse();
        Ok(chain)
    }

    pub fn default_path() -> Result<PathBuf> {
        Ok(crate::config_dir()?.join("hosts.enc"))
    }

    /// The hosts encrypted with `key`. Hosts in a plaintext `hosts.toml` beside it (left by
    /// an older Wiz) are added unless their account is already saved, then that file goes.
    pub fn load(path: &Path, key: &DataKey) -> Result<Self> {
        super::sealed::load(path, "hosts", key, |cfg: &mut Self, old: Self| {
            for h in old.hosts {
                if cfg.host(&h.account()).is_none() {
                    cfg.hosts.push(h);
                }
            }
        })
    }

    pub fn save(&self, path: &Path, key: &DataKey) -> Result<()> {
        super::sealed::save(path, "hosts", key, self)
    }
}
