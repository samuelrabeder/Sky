//! Verifies a release file against a Tauri/minisign signature.
//!
//!     sky-verify --pubkey <file|base64> --file <artifact> [--sig <file>] [--version <x.y.z>]
//!
//! `--sig` defaults to `<artifact>.sig`. The public key can be given as a
//! file (the `.pub` that `tauri signer generate` writes) or as the base64
//! text itself. With `--version`, the version recorded inside the signature
//! must equal it. Exit code 0 means the file verified.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use sky_update::verify::verify_tauri_signature;

fn read_arg_or_file(arg: &str) -> Result<String, String> {
    if Path::new(arg).is_file() {
        std::fs::read_to_string(arg).map_err(|e| format!("{arg}: {e}"))
    } else {
        Ok(arg.to_owned())
    }
}

fn run() -> Result<(), String> {
    let mut pubkey = None;
    let mut file = None;
    let mut sig = None;
    let mut version = None;
    let mut args = std::env::args().skip(1);
    while let Some(flag) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--pubkey" => pubkey = Some(value()?),
            "--file" => file = Some(PathBuf::from(value()?)),
            "--sig" => sig = Some(PathBuf::from(value()?)),
            "--version" => version = Some(value()?),
            other => return Err(format!("unknown argument {other}")),
        }
    }
    let pubkey = read_arg_or_file(&pubkey.ok_or("--pubkey is required")?)?;
    let file = file.ok_or("--file is required")?;
    let sig = sig.unwrap_or_else(|| {
        let mut s = file.clone().into_os_string();
        s.push(".sig");
        PathBuf::from(s)
    });
    let signature = std::fs::read_to_string(&sig).map_err(|e| format!("{}: {e}", sig.display()))?;
    let data = std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let verified = verify_tauri_signature(&pubkey, &signature, &data).map_err(|e| e.to_string())?;
    if let Some(expected) = version {
        match verified.signed_version.as_deref() {
            Some(v) if v == expected => {}
            Some(v) => return Err(format!("signed for version {v}, expected {expected}")),
            None => return Err("the signature records no version".into()),
        }
    }
    println!("OK {} ({})", file.display(), verified.trusted_comment);
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("sky-verify: {e}");
            ExitCode::FAILURE
        }
    }
}
