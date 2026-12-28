use super::*;

pub(super) fn parse(text: &str, default_user: &str) -> Vec<Raw> {
    let mut in_bookmarks = false;
    let mut group: Option<String> = None;
    let mut found = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(section) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            in_bookmarks = section == "Bookmarks" || section.starts_with("Bookmarks_");
            group = None;
            continue;
        }
        if !in_bookmarks {
            continue;
        }
        let Some((name, value)) = line.split_once('=') else {
            continue;
        };
        match name {
            "SubRep" => {
                group = Some(value.replace('\\', "/")).filter(|g| !g.is_empty());
            }
            "ImgNum" => {}
            _ => {
                if let Some(mut raw) = session(name, value, default_user) {
                    raw.host.group.clone_from(&group);
                    found.push(raw);
                }
            }
        }
    }
    found
}

fn session(name: &str, value: &str, default_user: &str) -> Option<Raw> {
    let settings = value.split('#').nth(2)?;
    let f: Vec<&str> = settings.split('%').collect();
    if f.first() != Some(&"0") {
        return None;
    }
    let field = |i: usize| f.get(i).copied().unwrap_or("").trim();
    let user = match field(3) {
        "" => default_user,
        u => u,
    };
    let key = field(14).replace("_CurrentDrive_", "C");
    let auth = if key.is_empty() {
        AuthMethod::Password
    } else {
        AuthMethod::Key { path: key.into() }
    };
    let jump = match field(8) {
        "" => None,
        j if j.contains("__PIPE__") => None,
        j => Some(match field(10) {
            "" => format!("{j}:{}", port(field(9))),
            u => format!("{u}@{j}:{}", port(field(9))),
        }),
    };
    Some(Raw {
        host: Host::new(name.trim(), field(1), port(field(2)), user, auth),
        jump,
        secret: None,
    })
}
