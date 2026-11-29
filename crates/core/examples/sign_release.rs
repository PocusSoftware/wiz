//! Release signing with the offline key whose public half is built into the updater.
//! New key:  cargo run -p wiz-core --example sign_release -- new KEY_FILE
//! Sign:     cargo run --release -p wiz-core --example sign_release -- sign KEY_FILE VERSION FILE...
//! Check:    cargo run --release -p wiz-core --example sign_release -- verify VERSION FILE...
use std::io::Write;
use std::path::Path;

use slh_dsa::signature::MultipartSigner;
use slh_dsa::{Sha2_256s, SigningKey};
use wiz_core::update::{signed_header, verify_signature};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn new_key(path: &Path) -> Result<()> {
    let mut seeds = [0u8; 96];
    getrandom::fill(&mut seeds)?;
    let key =
        SigningKey::<Sha2_256s>::slh_keygen_internal(&seeds[..32], &seeds[32..64], &seeds[64..]);
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    opts.open(path)?.write_all(&key.to_bytes())?;
    let public: Vec<String> = key
        .as_ref()
        .to_bytes()
        .iter()
        .map(|b| format!("0x{b:02x}"))
        .collect();
    println!("const PUBLIC_KEY: [u8; 64] = [{}];", public.join(", "));
    Ok(())
}

fn asset_name(file: &Path) -> Result<&str> {
    file.file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| format!("{} has no file name", file.display()).into())
}

fn sign(key: &Path, version: &str, files: &[String]) -> Result<()> {
    let key = SigningKey::<Sha2_256s>::try_from(std::fs::read(key)?.as_slice())
        .map_err(|_| "the key file is not a signing key")?;
    for file in files.iter().map(Path::new) {
        let bytes = std::fs::read(file)?;
        let header = signed_header(version, asset_name(file)?);
        let signature = key.try_multipart_sign(&[header.as_bytes(), &bytes])?;
        let mut out = file.as_os_str().to_owned();
        out.push(".sig");
        std::fs::write(out, signature.to_bytes())?;
    }
    verify(version, files)
}

fn verify(version: &str, files: &[String]) -> Result<()> {
    for file in files.iter().map(Path::new) {
        let mut sig = file.as_os_str().to_owned();
        sig.push(".sig");
        verify_signature(
            version,
            asset_name(file)?,
            &std::fs::read(file)?,
            &std::fs::read(sig)?,
        )?;
        println!("{}: signed by the key built into Wiz", file.display());
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [cmd, key] if cmd == "new" => new_key(Path::new(key)),
        [cmd, key, version, files @ ..] if cmd == "sign" && !files.is_empty() => {
            sign(Path::new(key), version, files)
        }
        [cmd, version, files @ ..] if cmd == "verify" && !files.is_empty() => {
            verify(version, files)
        }
        _ => Err(
            "usage: sign_release new KEY | sign KEY VERSION FILE... | verify VERSION FILE..."
                .into(),
        ),
    }
}
