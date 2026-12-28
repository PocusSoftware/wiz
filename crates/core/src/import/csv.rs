use super::*;
use crate::config::expand_home;

fn rows(text: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, quoted) {
            ('"', true) if chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            ('"', true) => quoted = false,
            ('"', false) if field.is_empty() => quoted = true,
            (',', false) => row.push(std::mem::take(&mut field)),
            ('\r', false) => {}
            ('\n', false) => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            _ => field.push(c),
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows.retain(|r| r.iter().any(|f| !f.trim().is_empty()));
    rows
}

const COLUMNS: [(&str, &[&str]); 7] = [
    ("name", &["name", "label", "title", "alias"]),
    (
        "host",
        &["host", "hostname", "address", "hostname/ip", "ip"],
    ),
    ("port", &["port"]),
    ("user", &["user", "username", "login"]),
    ("password", &["password"]),
    ("key", &["key", "key file", "identityfile", "identity file"]),
    ("group", &["group", "groups", "folder"]),
];

fn sealed(kind: Kind, plain: &str) -> Result<Option<(Kind, Secret)>> {
    if plain.is_empty() {
        return Ok(None);
    }
    Ok(Some((kind, Secret::new(plain)?)))
}

pub(super) fn parse(text: &str, default_user: &str) -> Result<Vec<Raw>> {
    let mut rows = rows(text).into_iter();
    let header: Vec<String> = rows
        .next()
        .unwrap_or_default()
        .iter()
        .map(|h| h.trim().to_lowercase())
        .collect();
    let col = |name: &str| {
        let (_, names) = COLUMNS.iter().find(|(n, _)| *n == name)?;
        header.iter().position(|h| names.contains(&h.as_str()))
    };
    let host_col = col("host")
        .ok_or_else(|| Error::Config("the CSV file has no host or hostname column".into()))?;
    let cols = COLUMNS.map(|(n, _)| col(n));
    let mut found = Vec::new();
    for row in rows {
        let get = |i: usize| cols[i].and_then(|c| row.get(c)).map_or("", |v| v.trim());
        let address = row.get(host_col).map_or("", |v| v.trim());
        let name = match get(0) {
            "" => address,
            n => n,
        };
        let user = match get(3) {
            "" => default_user,
            u => u,
        };
        let (auth, secret) = match (get(5), get(4)) {
            ("", pw) => (AuthMethod::Password, sealed(Kind::Password, pw)?),
            (key, pw) => (
                AuthMethod::Key {
                    path: expand_home(key),
                },
                sealed(Kind::KeyPassphrase, pw)?,
            ),
        };
        let mut h = Host::new(name, address, port(get(2)), user, auth);
        h.group = Some(get(6).to_string()).filter(|g| !g.is_empty());
        found.push(Raw {
            host: h,
            jump: None,
            secret,
        });
    }
    Ok(found)
}
