//! Verifying release files against a minisign public key.
//!
//! The Tauri CLI signs update artifacts with minisign-compatible keys and
//! stores both the public key (in the app) and the signature files (next to
//! the artifacts) as base64 of the usual minisign text files. The updater
//! plugin checks them inside the app; this module repeats the same check
//! independently so the release pipeline can refuse to publish a file that
//! does not verify, and so it can be tested without the GUI.

use base64::Engine;
use minisign_verify::{PublicKey, Signature};

/// A signature that verified.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verified {
    /// The signed ("trusted") comment, covered by the signature.
    pub trusted_comment: String,
    /// The release version recorded in the trusted comment, if any.
    pub signed_version: Option<String>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum VerifyError {
    #[error("the public key is not valid base64 text: {0}")]
    PublicKeyEncoding(String),
    #[error("the public key is not a minisign public key: {0}")]
    PublicKey(String),
    #[error("the signature is not valid base64 text: {0}")]
    SignatureEncoding(String),
    #[error("the signature file is malformed: {0}")]
    Signature(String),
    #[error("the signature does not match the file or the key")]
    Mismatch,
}

fn decode_text(b64: &str) -> Result<String, String> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .map_err(|e| e.to_string())?;
    String::from_utf8(bytes).map_err(|e| e.to_string())
}

/// Checks `data` against a Tauri-format signature and public key.
pub fn verify_tauri_signature(
    pubkey_b64: &str,
    signature_b64: &str,
    data: &[u8],
) -> Result<Verified, VerifyError> {
    let key_text = decode_text(pubkey_b64).map_err(VerifyError::PublicKeyEncoding)?;
    let key = PublicKey::decode(&key_text).map_err(|e| VerifyError::PublicKey(e.to_string()))?;
    let sig_text = decode_text(signature_b64).map_err(VerifyError::SignatureEncoding)?;
    let sig = Signature::decode(&sig_text).map_err(|e| VerifyError::Signature(e.to_string()))?;
    key.verify(data, &sig, false)
        .map_err(|_| VerifyError::Mismatch)?;
    let trusted_comment = sig.trusted_comment().to_owned();
    let signed_version = version_in_comment(&trusted_comment);
    Ok(Verified {
        trusted_comment,
        signed_version,
    })
}

/// Reads `version:<x>` from a trusted comment such as
/// `timestamp:1700000000\tfile:Sky.AppImage\tversion:0.2.0`.
pub fn version_in_comment(comment: &str) -> Option<String> {
    comment
        .split(['\t', ' '])
        .find_map(|part| part.strip_prefix("version:"))
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_read_from_the_trusted_comment() {
        assert_eq!(
            version_in_comment("timestamp:1\tfile:Sky.AppImage\tversion:0.2.0-beta.1"),
            Some("0.2.0-beta.1".into())
        );
        assert_eq!(version_in_comment("timestamp:1\tfile:x"), None);
        assert_eq!(version_in_comment("version:"), None);
        assert_eq!(version_in_comment(""), None);
    }

    #[test]
    fn garbage_is_rejected_with_a_specific_error() {
        assert!(matches!(
            verify_tauri_signature("!!!", "x", b""),
            Err(VerifyError::PublicKeyEncoding(_))
        ));
        let not_a_key = base64::engine::general_purpose::STANDARD.encode("hello");
        assert!(matches!(
            verify_tauri_signature(&not_a_key, "x", b""),
            Err(VerifyError::PublicKey(_))
        ));
    }
}
