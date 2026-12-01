//! Port forwards saved with a host, written the way `ssh -L`, `-R` and `-D` take them.

use std::fmt;

use serde::{Deserialize, Serialize};

use super::hosts::valid_host;

/// One port forward. Local ports are always bound to 127.0.0.1, remote ones to the server's
/// loopback, so nothing is opened to the network.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum Forward {
    /// `L8080:db:5432`: a local port reaches `host:port` as seen from the server.
    Local {
        listen: u16,
        host: String,
        port: u16,
    },
    /// `R9000:localhost:3000`: a port on the server reaches `host:port` as seen from here.
    Remote {
        listen: u16,
        host: String,
        port: u16,
    },
    /// `D1080`: a local SOCKS5 proxy that goes out through the server.
    Dynamic { listen: u16 },
}

impl Forward {
    /// Parse a comma separated list, like the host form takes it.
    pub fn parse_list(text: &str) -> Result<Vec<Self>, String> {
        let list = text
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(Self::parse)
            .collect::<Result<Vec<_>, _>>()?;
        check_unique(&list)?;
        Ok(list)
    }

    /// Parse one forward. Messages never repeat what was typed.
    pub fn parse(text: &str) -> Result<Self, String> {
        let bad = || "Port forwards look like L8080:localhost:80, R9000:localhost:3000 or D1080.";
        let mut chars = text.trim().chars();
        let kind = chars.next().map(|c| c.to_ascii_uppercase());
        let rest = chars.as_str().trim_start();
        let port = |s: &str| {
            s.parse::<u16>()
                .ok()
                .filter(|&p| p != 0)
                .ok_or("Forwarded ports must be 1-65535.")
        };
        if kind == Some('D') {
            return Ok(Self::Dynamic {
                listen: port(rest)?,
            });
        }
        let (listen, target) = rest.split_once(':').ok_or_else(bad)?;
        let (host, to) = target.rsplit_once(':').ok_or_else(bad)?;
        let host = host
            .strip_prefix('[')
            .and_then(|h| h.strip_suffix(']'))
            .unwrap_or(host);
        if !valid_host(host) {
            return Err("A forward's target must be a hostname or IP address.".into());
        }
        let (listen, host, port) = (port(listen)?, host.to_string(), port(to)?);
        match kind {
            Some('L') => Ok(Self::Local { listen, host, port }),
            Some('R') => Ok(Self::Remote { listen, host, port }),
            _ => Err(bad().into()),
        }
    }

    /// The local port this forward listens on, if it listens here.
    pub fn local_port(&self) -> Option<u16> {
        match self {
            Self::Local { listen, .. } | Self::Dynamic { listen } => Some(*listen),
            Self::Remote { .. } => None,
        }
    }
}

/// Two forwards can't listen on the same port, here or on the server.
pub fn check_unique(list: &[Forward]) -> Result<(), String> {
    for (i, f) in list.iter().enumerate() {
        let clash = list[..i].iter().any(|e| match (e, f) {
            (Forward::Remote { listen: a, .. }, Forward::Remote { listen: b, .. }) => a == b,
            _ => e.local_port().is_some() && e.local_port() == f.local_port(),
        });
        if clash {
            return Err("Two port forwards listen on the same port.".into());
        }
    }
    Ok(())
}

impl fmt::Display for Forward {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let target = |host: &str| {
            if host.contains(':') {
                format!("[{host}]")
            } else {
                host.to_string()
            }
        };
        match self {
            Self::Local { listen, host, port } => write!(f, "L{listen}:{}:{port}", target(host)),
            Self::Remote { listen, host, port } => write!(f, "R{listen}:{}:{port}", target(host)),
            Self::Dynamic { listen } => write!(f, "D{listen}"),
        }
    }
}

impl TryFrom<String> for Forward {
    type Error = String;

    fn try_from(s: String) -> Result<Self, String> {
        Self::parse(&s)
    }
}

impl From<Forward> for String {
    fn from(f: Forward) -> Self {
        f.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_three_kinds() {
        assert_eq!(
            Forward::parse_list("L8080:localhost:80, r 9000:10.0.0.5:3000,D1080").unwrap(),
            vec![
                Forward::Local {
                    listen: 8080,
                    host: "localhost".into(),
                    port: 80
                },
                Forward::Remote {
                    listen: 9000,
                    host: "10.0.0.5".into(),
                    port: 3000
                },
                Forward::Dynamic { listen: 1080 },
            ]
        );
        assert_eq!(
            Forward::parse("L5432:[::1]:5432").unwrap().to_string(),
            "L5432:[::1]:5432"
        );
    }

    #[test]
    fn refuses_bad_forwards() {
        for bad in [
            "8080:localhost:80",
            "L8080",
            "L0:localhost:80",
            "L8080:localhost:99999",
            "L8080:bad host:80",
            "X1:a:2",
            "D",
        ] {
            assert!(Forward::parse(bad).is_err(), "{bad}");
        }
        assert!(Forward::parse_list("L8080:a:1, D8080").is_err());
        assert!(Forward::parse_list("R80:a:1, R80:b:2").is_err());
        // A remote port may match a local one: they live on different machines.
        assert!(Forward::parse_list("L80:a:1, R80:b:2").is_ok());
    }
}
