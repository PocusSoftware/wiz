//! Command-line options: `--local` opens a terminal on this computer, `--cwd <folder>` (or a
//! bare `<folder>`, as file managers pass it) opens one in that folder and implies `--local`.
//! A relative folder is resolved against the folder Wiz was started from.

use std::path::PathBuf;

/// A local terminal to open at startup.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Launch {
    /// Folder to start in; the home folder when `None`.
    pub cwd: Option<PathBuf>,
}

/// Read the options from `args` (without the program name). `None` when none asked for a
/// terminal. A relative `--cwd` is resolved against `base`, the folder Wiz was started from.
pub fn parse<I: IntoIterator<Item = String>>(args: I, base: Option<PathBuf>) -> Option<Launch> {
    let mut local = false;
    let mut cwd: Option<String> = None;
    let mut args = args.into_iter();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--local" => local = true,
            "--cwd" => cwd = args.next().or(cwd),
            _ => {
                if let Some(v) = a.strip_prefix("--cwd=") {
                    cwd = Some(v.to_string());
                } else if !a.starts_with('-') && cwd.is_none() {
                    cwd = Some(a);
                }
            }
        }
    }
    let cwd = cwd.filter(|c| !c.is_empty());
    if !local && cwd.is_none() {
        return None;
    }
    let cwd = cwd.map(PathBuf::from).map(|p| match &base {
        Some(b) if p.is_relative() => b.join(p),
        _ => p,
    });
    Some(Launch { cwd })
}

pub fn folder_from_url(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(hex) = rest.get(i + 1..i + 3)
            && let Ok(b) = u8::from_str_radix(hex, 16)
        {
            out.push(b);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    let path = PathBuf::from(String::from_utf8(out).ok()?);
    path.is_dir().then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(args: &[&str], base: Option<&str>) -> Option<Launch> {
        parse(args.iter().map(ToString::to_string), base.map(PathBuf::from))
    }

    #[test]
    fn no_options_opens_nothing() {
        assert_eq!(p(&[], None), None);
        assert_eq!(p(&["--unknown"], None), None);
    }

    #[test]
    fn local_opens_the_default_terminal() {
        assert_eq!(p(&["--local"], None), Some(Launch { cwd: None }));
    }

    #[test]
    fn cwd_implies_local_and_takes_a_path() {
        let want = Some(Launch {
            cwd: Some(PathBuf::from("D:\\proj")),
        });
        assert_eq!(p(&["--cwd", "D:\\proj"], None), want);
        assert_eq!(p(&["--cwd=D:\\proj"], None), want);
        assert_eq!(p(&["--local", "--cwd", "D:\\proj"], None), want);
    }

    #[test]
    fn a_bare_folder_argument_opens_a_terminal_there() {
        let want = Some(Launch {
            cwd: Some(PathBuf::from("/home/me/proj")),
        });
        assert_eq!(p(&["/home/me/proj"], None), want);
        assert_eq!(p(&["--local", "/home/me/proj"], None), want);
    }

    #[test]
    fn relative_cwd_is_joined_to_the_start_folder() {
        let got = p(&["--cwd", "sub"], Some("base")).unwrap();
        assert_eq!(got.cwd, Some(PathBuf::from("base").join("sub")));
    }

    #[test]
    fn file_urls_become_existing_folders() {
        let dir = tempfile::tempdir().unwrap();
        let spaced = dir.path().join("my proj");
        std::fs::create_dir(&spaced).unwrap();
        let url = format!("file://{}", spaced.to_string_lossy().replace(' ', "%20"));
        assert_eq!(folder_from_url(&url), Some(spaced));
        assert_eq!(folder_from_url("https://example.com/x"), None);
        assert_eq!(folder_from_url("file:///no/such/folder/anywhere"), None);
    }

    #[test]
    fn a_missing_or_empty_cwd_value_is_ignored() {
        assert_eq!(p(&["--cwd"], None), None);
        assert_eq!(p(&["--cwd="], None), None);
        assert_eq!(p(&["--local", "--cwd"], None), Some(Launch { cwd: None }));
    }
}
