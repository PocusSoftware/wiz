use super::*;
use crate::config::{Forward, expand_home};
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
            let all = |key: &'static str| {
                blocks
                    .iter()
                    .filter(|b| b.matches(alias))
                    .flat_map(|b| &b.options)
                    .filter(move |(k, _)| k == key)
                    .map(|(_, v)| v.as_str())
            };
            let jump = get("proxyjump")
                .filter(|j| !j.eq_ignore_ascii_case("none") && !j.contains(','))
                .map(String::from);
            let mut host = Host::new(
                alias,
                address,
                get("port").map_or(22, port),
                get("user").unwrap_or(default_user),
                auth,
            );
            let yes = |key| get(key).is_some_and(|v: &str| v.eq_ignore_ascii_case("yes"));
            host.forward_agent = yes("forwardagent");
            host.forward_x11 = yes("forwardx11");
            let specs = [
                ("localforward", 'L'),
                ("remoteforward", 'R'),
                ("dynamicforward", 'D'),
            ]
            .into_iter()
            .flat_map(|(key, kind)| all(key).map(move |v| format!("{kind}{}", forward_spec(v))));
            for f in specs.filter_map(|s| Forward::parse(&s).ok()) {
                let mut with = host.forwards.clone();
                with.push(f);
                if crate::config::check_forwards(&with).is_ok() {
                    host.forwards = with;
                }
            }
            Raw {
                host,
                jump,
                secret: None,
            }
        })
        .collect()
}

/// `8080 db:5432` as ssh_config writes a forward, in the `8080:db:5432` form. A bind address
/// other than loopback is dropped: forwards here never listen on the network.
fn forward_spec(value: &str) -> String {
    let mut parts = value.split_whitespace();
    let listen = parts.next().unwrap_or_default();
    let listen = match listen.rsplit_once(':') {
        Some((bind, port)) if ["localhost", "127.0.0.1", "[::1]"].contains(&bind) => port,
        Some(_) => "",
        None => listen,
    };
    match parts.next() {
        Some(to) => format!("{listen}:{to}"),
        None => listen.to_string(),
    }
}
