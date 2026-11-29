//! Looking up the newest Wiz release on GitHub and fetching the file for this platform.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use slh_dsa::signature::MultipartVerifier;
use slh_dsa::{ParameterSet, Sha2_256s, Signature, VerifyingKey};

use crate::{Error, Result};

pub const REPO: &str = "PocusSoftware/wiz";
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
const NOTES_MAX: usize = 4000;
const PUBLIC_KEY: [u8; 64] = [
    0x8a, 0xd5, 0x86, 0x16, 0x3d, 0xa1, 0x4a, 0xc1, 0xa8, 0x79, 0xa6, 0xac, 0xd7, 0xae, 0x66, 0x32,
    0xeb, 0xaa, 0x83, 0xc8, 0xad, 0x68, 0xa4, 0x46, 0xc3, 0x96, 0xa4, 0xc0, 0xbf, 0x50, 0x70, 0xa4,
    0x45, 0x6b, 0xc6, 0x51, 0x59, 0xd8, 0x11, 0x6b, 0x6e, 0x93, 0xa0, 0xf8, 0x38, 0x25, 0x18, 0x70,
    0x93, 0x79, 0xed, 0xae, 0x26, 0xe5, 0x89, 0xc8, 0x6e, 0x41, 0xee, 0x67, 0xcd, 0xfe, 0xd9, 0x3a,
];

#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub version: String,
    pub notes: String,
    pub page: String,
    pub asset: Asset,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
    pub signature_url: Option<String>,
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    size: u64,
}

pub fn asset_name() -> Option<&'static str> {
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        Some("Wiz-macOS-arm64.zip")
    } else if cfg!(all(windows, target_arch = "x86_64")) {
        Some("Wiz-windows-x64.exe")
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some("wiz-linux-x86_64.tar.gz")
    } else {
        None
    }
}

fn version_parts(v: &str) -> Option<[u64; 3]> {
    let mut it = v.trim().trim_start_matches('v').split('.');
    let mut out = [0; 3];
    for slot in &mut out {
        *slot = it.next()?.parse().ok()?;
    }
    it.next().is_none().then_some(out)
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    matches!(
        (version_parts(candidate), version_parts(current)),
        (Some(a), Some(b)) if a > b
    )
}

pub fn parse_release(json: &str, asset: &str) -> Result<Option<Release>> {
    let r: GhRelease = serde_json::from_str(json).map_err(|e| Error::Update(e.to_string()))?;
    if r.draft || r.prerelease || version_parts(&r.tag_name).is_none() {
        return Ok(None);
    }
    let find = |name: &str| r.assets.iter().find(|a| a.name == name);
    let Some(a) = find(asset) else {
        return Ok(None);
    };
    Ok(Some(Release {
        version: r.tag_name.trim_start_matches('v').to_string(),
        notes: cut(r.body.unwrap_or_default()),
        page: r.html_url,
        asset: Asset {
            name: a.name.clone(),
            url: a.browser_download_url.clone(),
            size: a.size,
            signature_url: find(&format!("{asset}.sig")).map(|s| s.browser_download_url.clone()),
        },
    }))
}

fn cut(mut notes: String) -> String {
    if notes.len() > NOTES_MAX {
        let mut end = NOTES_MAX;
        while !notes.is_char_boundary(end) {
            end -= 1;
        }
        notes.truncate(end);
        notes.push_str("...");
    }
    notes
}

fn parse_notes(json: &str) -> Result<String> {
    let r: GhRelease = serde_json::from_str(json).map_err(|e| Error::Update(e.to_string()))?;
    Ok(cut(r.body.unwrap_or_default()))
}

fn api(path: &str) -> Result<String> {
    let url = format!("https://api.github.com/repos/{REPO}/{path}");
    let out = curl(&[
        "-fsSL".as_ref(),
        "--max-time".as_ref(),
        "20".as_ref(),
        "-H".as_ref(),
        "Accept: application/vnd.github+json".as_ref(),
        "-H".as_ref(),
        "User-Agent: Wiz".as_ref(),
        url.as_ref(),
    ])?;
    String::from_utf8(out).map_err(|e| Error::Update(e.to_string()))
}

pub fn newer_release() -> Result<Option<Release>> {
    let Some(asset) = asset_name() else {
        return Ok(None);
    };
    let json = api("releases/latest")?;
    Ok(parse_release(&json, asset)?.filter(|r| is_newer(&r.version, CURRENT)))
}

pub fn release_notes(version: &str) -> Result<String> {
    parse_notes(&api(&format!("releases/tags/v{version}"))?)
}

pub fn release_page(version: &str) -> String {
    format!("https://github.com/{REPO}/releases/tag/v{version}")
}

pub fn download(r: &Release, dest: &Path) -> Result<()> {
    let Some(signature_url) = &r.asset.signature_url else {
        return Err(Error::Update("the release is not signed".into()));
    };
    let signature = curl(&[
        "-fsSL".as_ref(),
        "--max-time".as_ref(),
        "60".as_ref(),
        "--max-filesize".as_ref(),
        "65536".as_ref(),
        signature_url.as_ref(),
    ])?;
    curl(&[
        "-fsSL".as_ref(),
        "--max-time".as_ref(),
        "900".as_ref(),
        "-o".as_ref(),
        dest.as_os_str(),
        r.asset.url.as_ref(),
    ])?;
    verify(dest, r, &signature)
}

fn verify(path: &Path, r: &Release, signature: &[u8]) -> Result<()> {
    let bytes = std::fs::read(path)?;
    if bytes.len() as u64 != r.asset.size {
        return Err(Error::Update("the download is incomplete".into()));
    }
    verify_signature(&r.version, &r.asset.name, &bytes, signature)
}

pub fn signed_header(version: &str, asset: &str) -> String {
    format!("wiz release {version} {asset}\n")
}

pub fn verify_signature(version: &str, asset: &str, file: &[u8], signature: &[u8]) -> Result<()> {
    let key = VerifyingKey::<Sha2_256s>::try_from(&PUBLIC_KEY[..])
        .map_err(|_| Error::Update("the update key is invalid".into()))?;
    check(&key, version, asset, file, signature)
}

fn check<P: ParameterSet>(
    key: &VerifyingKey<P>,
    version: &str,
    asset: &str,
    file: &[u8],
    signature: &[u8],
) -> Result<()> {
    let bad = || Error::Update("the download is not signed by Wiz".into());
    let signature = Signature::<P>::try_from(signature).map_err(|_| bad())?;
    key.multipart_verify(
        &[signed_header(version, asset).as_bytes(), file],
        &signature,
    )
    .map_err(|_| bad())
}

fn curl_bin() -> PathBuf {
    if cfg!(target_os = "macos") {
        PathBuf::from("/usr/bin/curl")
    } else if cfg!(windows) {
        std::env::var_os("SystemRoot")
            .map(|r| PathBuf::from(r).join(r"System32\curl.exe"))
            .unwrap_or_else(|| PathBuf::from("curl.exe"))
    } else {
        PathBuf::from("curl")
    }
}

fn curl(args: &[&OsStr]) -> Result<Vec<u8>> {
    let out = crate::process::command(curl_bin()).args(args).output()?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(Error::Update(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::LazyLock;

    use slh_dsa::signature::MultipartSigner;
    use slh_dsa::{Sha2_128f, SigningKey};

    use super::*;

    const JSON: &str = r#"{
        "tag_name": "v0.26.0",
        "body": "Faster search",
        "html_url": "https://github.com/PocusSoftware/wiz/releases/tag/v0.26.0",
        "draft": false,
        "prerelease": false,
        "assets": [
            {"name": "Wiz-windows-x64.exe", "browser_download_url": "https://e/w", "size": 3},
            {"name": "Wiz-windows-x64.exe.sig", "browser_download_url": "https://e/ws", "size": 29792},
            {"name": "Wiz-macOS-arm64.zip", "browser_download_url": "https://e/m", "size": 5}
        ]
    }"#;

    #[test]
    fn compares_versions_by_number() {
        assert!(is_newer("v0.26.0", "0.25.3"));
        assert!(is_newer("0.25.10", "0.25.9"));
        assert!(is_newer("1.0.0", "0.99.99"));
        assert!(!is_newer("0.25.3", "0.25.3"));
        assert!(!is_newer("0.25.2", "0.25.3"));
        assert!(!is_newer("nightly", "0.25.3"));
        assert!(!is_newer("0.26", "0.25.3"));
        assert!(!is_newer("0.26.0-beta.1", "0.25.3"));
    }

    #[test]
    fn picks_this_platforms_file() {
        let r = parse_release(JSON, "Wiz-windows-x64.exe").unwrap().unwrap();
        assert_eq!(r.version, "0.26.0");
        assert_eq!(r.notes, "Faster search");
        assert_eq!(r.asset.url, "https://e/w");
        assert_eq!(r.asset.signature_url.as_deref(), Some("https://e/ws"));
        let m = parse_release(JSON, "Wiz-macOS-arm64.zip").unwrap().unwrap();
        assert_eq!(m.asset.signature_url, None);
        assert_eq!(
            parse_release(JSON, "wiz-linux-x86_64.tar.gz").unwrap(),
            None
        );
    }

    #[test]
    fn skips_drafts_prereleases_and_odd_tags() {
        for (from, to) in [
            (r#""draft": false"#, r#""draft": true"#),
            (r#""prerelease": false"#, r#""prerelease": true"#),
            ("v0.26.0", "latest"),
        ] {
            let json = JSON.replace(from, to);
            assert_eq!(parse_release(&json, "Wiz-windows-x64.exe").unwrap(), None);
        }
    }

    #[test]
    fn long_notes_are_cut() {
        let json = JSON.replace("Faster search", &"é".repeat(NOTES_MAX));
        let r = parse_release(&json, "Wiz-windows-x64.exe")
            .unwrap()
            .unwrap();
        assert!(r.notes.len() <= NOTES_MAX + 3 && r.notes.ends_with("..."));
    }

    #[test]
    fn notes_come_from_any_release_and_are_cut() {
        assert_eq!(parse_notes(JSON).unwrap(), "Faster search");
        let none = JSON.replace(r#""body": "Faster search","#, "");
        assert_eq!(parse_notes(&none).unwrap(), "");
        let long = JSON.replace("Faster search", &"é".repeat(NOTES_MAX));
        assert!(parse_notes(&long).unwrap().ends_with("..."));
        assert!(parse_notes("not json").is_err());
    }

    fn test_key() -> SigningKey<Sha2_128f> {
        SigningKey::slh_keygen_internal(&[1; 16], &[2; 16], &[3; 16])
    }

    static SIGNATURE: LazyLock<Vec<u8>> = LazyLock::new(|| {
        test_key()
            .try_multipart_sign(&[signed_header("0.26.0", "w").as_bytes(), b"abc"])
            .unwrap()
            .to_bytes()
            .to_vec()
    });

    fn release(size: u64, signature_url: Option<&str>) -> Release {
        Release {
            version: "0.26.0".into(),
            notes: String::new(),
            page: String::new(),
            asset: Asset {
                name: "w".into(),
                url: String::new(),
                size,
                signature_url: signature_url.map(String::from),
            },
        }
    }

    #[test]
    fn signatures_cover_the_file_version_and_name() {
        let key = test_key();
        let vk = key.as_ref();
        let sig = SIGNATURE.as_slice();
        assert!(check(vk, "0.26.0", "w", b"abc", sig).is_ok());
        assert!(check(vk, "0.26.0", "w", b"abd", sig).is_err());
        assert!(check(vk, "0.26.1", "w", b"abc", sig).is_err());
        assert!(check(vk, "0.26.0", "x", b"abc", sig).is_err());
        assert!(check(vk, "0.26.0", "w", b"abc", &sig[1..]).is_err());
        let other = SigningKey::<Sha2_128f>::slh_keygen_internal(&[4; 16], &[5; 16], &[6; 16]);
        assert!(check(other.as_ref(), "0.26.0", "w", b"abc", sig).is_err());
    }

    #[test]
    fn downloads_need_the_size_and_the_built_in_key() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("w");
        std::fs::write(&f, b"abc").unwrap();
        let err = |r: Result<()>| r.unwrap_err().to_string();
        assert!(err(verify(&f, &release(4, None), &SIGNATURE)).contains("incomplete"));
        assert!(err(verify(&f, &release(3, None), &SIGNATURE)).contains("not signed by Wiz"));
    }

    #[test]
    fn unsigned_releases_are_refused() {
        let d = tempfile::tempdir().unwrap();
        let err = download(&release(3, None), &d.path().join("w")).unwrap_err();
        assert!(err.to_string().contains("not signed"));
        assert!(!d.path().join("w").exists());
    }
}
