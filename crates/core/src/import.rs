mod csv;
mod mobaxterm;
mod putty;
mod ssh_config;

use std::path::{Path, PathBuf};

use crate::config::{AuthMethod, Host, Protocol, parse_target};
use crate::secrets::{Kind, Secret};
use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    SshConfig,
    MobaXterm,
    Putty,
    Csv,
}

impl Source {
    pub fn name(self) -> &'static str {
        match self {
            Source::SshConfig => "SSH config",
            Source::MobaXterm => "MobaXterm",
            Source::Putty => "PuTTY",
            Source::Csv => "CSV",
        }
    }

    pub fn detect(path: &Path, text: &str) -> Option<Self> {
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if ext == "mxtsessions" || text.contains("[Bookmarks") {
            Some(Source::MobaXterm)
        } else if ext == "reg" || text.contains("SimonTatham\\PuTTY\\Sessions") {
            Some(Source::Putty)
        } else if ext == "csv" {
            Some(Source::Csv)
        } else if text.lines().any(|l| {
            l.trim_start()
                .get(..5)
                .is_some_and(|k| k.eq_ignore_ascii_case("host ") || k.eq_ignore_ascii_case("host="))
        }) {
            Some(Source::SshConfig)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum State {
    New,
    Duplicate,
    Invalid(String),
}

#[derive(Debug, Clone)]
pub struct Candidate {
    pub host: Host,
    pub secret: Option<(Kind, Secret)>,
    pub state: State,
}

struct Raw {
    host: Host,
    jump: Option<String>,
    secret: Option<(Kind, Secret)>,
}

fn host(name: &str, address: &str, port: u16, user: &str, auth: AuthMethod) -> Host {
    Host {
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
        startup: None,
        forward_agent: false,
        forward_x11: false,
        forwards: Vec::new(),
        protocol: Protocol::Ssh,
        domain: None,
        auth,
    }
}

fn port(text: &str) -> u16 {
    match text.trim() {
        "" => 22,
        p => p.parse().unwrap_or(0),
    }
}

pub fn known() -> Vec<(Source, PathBuf)> {
    let mut found = Vec::new();
    if let Some(home) = std::env::home_dir() {
        found.push((Source::SshConfig, home.join(".ssh/config")));
    }
    #[cfg(windows)]
    if let Some(d) = std::env::var_os("APPDATA") {
        found.push((
            Source::MobaXterm,
            PathBuf::from(d).join("MobaXterm/MobaXterm.ini"),
        ));
    }
    found.retain(|(_, p)| p.is_file());
    found
}

fn decode(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xff, 0xfe]) {
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(s) => s.into(),
        Err(_) => bytes.iter().map(|&b| char::from(b)).collect(),
    }
}

pub fn read(
    path: &Path,
    default_user: &str,
    existing: &[Host],
) -> Result<(Source, Vec<Candidate>)> {
    let text = decode(&std::fs::read(path)?);
    let source = Source::detect(path, &text)
        .ok_or_else(|| Error::Config("not a file Wiz can import hosts from".into()))?;
    Ok((source, parse(source, &text, default_user, existing)?))
}

pub fn parse(
    source: Source,
    text: &str,
    default_user: &str,
    existing: &[Host],
) -> Result<Vec<Candidate>> {
    let raws = match source {
        Source::SshConfig => ssh_config::parse(text, default_user),
        Source::MobaXterm => mobaxterm::parse(text, default_user),
        Source::Putty => putty::parse(text, default_user),
        Source::Csv => csv::parse(text, default_user)?,
    };
    Ok(finish(raws, default_user, existing))
}

fn finish(raws: Vec<Raw>, default_user: &str, existing: &[Host]) -> Vec<Candidate> {
    let saved = |account: &str| {
        existing.iter().any(|h| h.account() == account)
            || raws.iter().any(|r| r.host.account() == account)
    };
    let jumps: Vec<Option<String>> = raws
        .iter()
        .map(|r| {
            let spec = r.jump.as_deref()?;
            let account = match raws.iter().find(|o| o.host.name == spec) {
                Some(o) => o.host.account(),
                None => {
                    let (u, h, p) = parse_target(spec, default_user).ok()?;
                    format!("{u}@{h}:{p}")
                }
            };
            (account != r.host.account() && saved(&account)).then_some(account)
        })
        .collect();
    let mut seen: Vec<String> = Vec::new();
    raws.into_iter()
        .zip(jumps)
        .map(|(r, jump)| {
            let host = Host { jump, ..r.host };
            let account = host.account();
            let state = match host.validate() {
                Err(e) => State::Invalid(e),
                Ok(()) if existing.iter().any(|h| h.account() == account) => State::Duplicate,
                Ok(()) if seen.contains(&account) => State::Duplicate,
                Ok(()) => {
                    seen.push(account);
                    State::New
                }
            };
            Candidate {
                host,
                secret: r.secret,
                state,
            }
        })
        .collect()
}

pub fn store_secrets(picked: &[Candidate]) -> usize {
    picked
        .iter()
        .filter_map(|c| {
            let (kind, secret) = c.secret.as_ref()?;
            crate::secrets::set(*kind, &c.host.account(), &secret.reveal()).err()
        })
        .count()
}

pub fn add(hosts: &mut Vec<Host>, mut picked: Vec<Host>) {
    let accounts: Vec<String> = hosts.iter().chain(&picked).map(Host::account).collect();
    for h in &mut picked {
        if h.jump.as_ref().is_some_and(|j| !accounts.contains(j)) {
            h.jump = None;
        }
    }
    hosts.extend(picked);
}

#[cfg(test)]
mod tests;
