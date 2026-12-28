use super::*;

const SESSIONS: &str = "\\Software\\SimonTatham\\PuTTY\\Sessions\\";

struct Session {
    name: String,
    values: Vec<(String, String)>,
}

impl Session {
    fn get(&self, key: &str) -> &str {
        self.values
            .iter()
            .find(|(k, _)| k == key)
            .map_or("", |(_, v)| v.as_str())
    }

    fn into_raw(self, default_user: &str) -> Option<Raw> {
        if !matches!(self.get("Protocol"), "" | "ssh") || self.get("HostName").is_empty() {
            return None;
        }
        let (user, address) = match self.get("HostName").rsplit_once('@') {
            Some((u, h)) => (u, h),
            None => (self.get("UserName"), self.get("HostName")),
        };
        let user = if user.is_empty() { default_user } else { user };
        let auth = match self.get("PublicKeyFile") {
            "" => AuthMethod::Password,
            k => AuthMethod::Key { path: k.into() },
        };
        Some(Raw {
            host: Host::new(
                &self.name,
                address,
                port(self.get("PortNumber")),
                user,
                auth,
            ),
            jump: None,
            secret: None,
        })
    }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let Some(v) = s
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn value(v: &str) -> Option<String> {
    if let Some(hex) = v.strip_prefix("dword:") {
        return u32::from_str_radix(hex.trim(), 16)
            .ok()
            .map(|n| n.to_string());
    }
    let inner = v.strip_prefix('"')?.strip_suffix('"')?;
    Some(inner.replace("\\\\", "\\").replace("\\\"", "\""))
}

pub(super) fn parse(text: &str, default_user: &str) -> Vec<Raw> {
    let mut sessions: Vec<Session> = Vec::new();
    let mut current: Option<Session> = None;
    for line in text.lines() {
        let line = line.trim();
        if let Some(key) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            sessions.extend(current.take());
            current = key.split_once(SESSIONS).map(|(_, name)| Session {
                name: percent_decode(name),
                values: Vec::new(),
            });
            continue;
        }
        let Some(s) = current.as_mut() else {
            continue;
        };
        if let Some((k, v)) = line.split_once('=')
            && let Some(k) = k.strip_prefix('"').and_then(|k| k.strip_suffix('"'))
            && let Some(v) = value(v)
        {
            s.values.push((k.into(), v));
        }
    }
    sessions.extend(current);
    sessions
        .into_iter()
        .filter_map(|s| s.into_raw(default_user))
        .collect()
}
