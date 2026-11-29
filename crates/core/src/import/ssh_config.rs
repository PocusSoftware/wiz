use super::*;
use crate::config::expand_home;
use crate::privacy::glob;

struct Block {
    patterns: Vec<String>,
    options: Vec<(String, String)>,
}

impl Block {
    fn matches(&self, alias: &str) -> bool {
        let mut hit = false;
        for p in &self.patterns {
            match p.strip_prefix('!') {
                Some(neg) if glob(neg, alias) => return false,
                Some(_) => {}
                None => hit |= glob(p, alias),
            }
        }
        hit
    }
}

fn unquote(s: &str) -> &str {
    s.strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(s)
}

fn split(line: &str) -> Option<(String, &str)> {
    let end = line.find(|c: char| c.is_whitespace() || c == '=')?;
    let (key, rest) = line.split_at(end);
    let rest = rest.trim_start();
    let rest = rest.strip_prefix('=').unwrap_or(rest).trim();
    Some((key.to_ascii_lowercase(), rest))
}

pub(super) fn parse(text: &str, default_user: &str) -> Vec<Raw> {
    let mut blocks = vec![Block {
        patterns: vec!["*".into()],
        options: Vec::new(),
    }];
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = split(line) else {
            continue;
        };
        match key.as_str() {
            "host" => blocks.push(Block {
                patterns: value
                    .split_whitespace()
                    .map(|p| unquote(p).into())
                    .collect(),
                options: Vec::new(),
            }),
            "match" => blocks.push(Block {
                patterns: Vec::new(),
                options: Vec::new(),
            }),
            _ => {
                if let Some(b) = blocks.last_mut() {
                    b.options.push((key, unquote(value).into()));
                }
            }
        }
    }
    let mut aliases: Vec<&str> = Vec::new();
    for p in blocks.iter().skip(1).flat_map(|b| &b.patterns) {
        if !p.contains(['*', '?', '!']) && !aliases.contains(&p.as_str()) {
            aliases.push(p);
        }
    }
    aliases
        .into_iter()
        .map(|alias| {
            let get = |key: &str| {
                blocks
                    .iter()
                    .filter(|b| b.matches(alias))
                    .flat_map(|b| &b.options)
                    .find(|(k, _)| k == key)
                    .map(|(_, v)| v.as_str())
            };
            let address = get("hostname").map_or_else(|| alias.into(), |h| h.replace("%h", alias));
            let auth = match get("identityfile") {
                Some(path) => AuthMethod::Key {
                    path: expand_home(path),
                },
                None => AuthMethod::Agent,
            };
            let jump = get("proxyjump")
                .filter(|j| !j.eq_ignore_ascii_case("none") && !j.contains(','))
                .map(String::from);
            Raw {
                host: host(
                    alias,
                    &address,
                    get("port").map_or(22, port),
                    get("user").unwrap_or(default_user),
                    auth,
                ),
                jump,
                secret: None,
            }
        })
        .collect()
}
