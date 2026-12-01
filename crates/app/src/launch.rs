use std::ffi::OsString;
use std::path::PathBuf;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Launch {
    /// Folder to start in, `None` for the home folder.
    pub cwd: Option<PathBuf>,
}

pub fn parse<I: IntoIterator<Item = OsString>>(args: I, base: Option<PathBuf>) -> Option<Launch> {
    let mut local = false;
    let mut cwd: Option<OsString> = None;
    let mut args = args.into_iter();
    while let Some(a) = args.next() {
        let text = a.to_str();
        match text {
            Some("--local") => local = true,
            Some("--cwd") => cwd = args.next().or(cwd),
            Some(t) if let Some(v) = t.strip_prefix("--cwd=") => cwd = Some(v.into()),
            _ if text.is_some_and(|t| t.starts_with('-')) || cwd.is_some() => {}
            _ => cwd = Some(a),
        }
    }
    let cwd = cwd.filter(|c| !c.is_empty()).map(|c| match c.to_str() {
        Some(t) if let Some(dir) = t.strip_suffix('"') => {
            format!("{dir}{}", std::path::MAIN_SEPARATOR).into()
        }
        _ => c,
    });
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
        parse(args.iter().map(OsString::from), base.map(PathBuf::from))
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
    fn a_drive_root_from_the_folder_menu_keeps_its_backslash() {
        let want = Some(Launch {
            cwd: Some(PathBuf::from(format!("C:{}", std::path::MAIN_SEPARATOR))),
        });
        assert_eq!(p(&["--cwd", "C:\""], None), want);
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_name_that_is_not_utf8_is_kept() {
        use std::os::unix::ffi::OsStringExt;
        let name = OsString::from_vec(b"/tmp/caf\xe9".to_vec());
        let got = parse([OsString::from("--cwd"), name.clone()], None);
        assert_eq!(
            got,
            Some(Launch {
                cwd: Some(name.into())
            })
        );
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
