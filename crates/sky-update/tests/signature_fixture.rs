//! Verifies a real signature made by the Tauri CLI (`tauri signer sign`) with
//! a throw-away key whose private half was discarded. The fixtures are
//! public test data and protect no real release.

use sky_update::verify::{verify_tauri_signature, VerifyError};

const PUBKEY: &str = include_str!("fixtures/test.pub");
const OTHER_PUBKEY: &str = include_str!("fixtures/other.pub");
const PAYLOAD: &[u8] = include_bytes!("fixtures/payload.bin");
const SIGNATURE: &str = include_str!("fixtures/payload.bin.sig");

#[test]
fn a_signature_made_by_the_tauri_cli_verifies() {
    let ok = verify_tauri_signature(PUBKEY, SIGNATURE, PAYLOAD).expect("valid signature");
    assert!(ok.trusted_comment.contains("file:payload.bin"));
}

#[test]
fn a_changed_file_fails() {
    let mut tampered = PAYLOAD.to_vec();
    tampered[0] ^= 1;
    assert_eq!(
        verify_tauri_signature(PUBKEY, SIGNATURE, &tampered),
        Err(VerifyError::Mismatch)
    );
    assert_eq!(
        verify_tauri_signature(PUBKEY, SIGNATURE, b""),
        Err(VerifyError::Mismatch)
    );
}

#[test]
fn another_key_fails() {
    assert_eq!(
        verify_tauri_signature(OTHER_PUBKEY, SIGNATURE, PAYLOAD),
        Err(VerifyError::Mismatch)
    );
}

#[test]
fn a_tampered_trusted_comment_fails() {
    use base64::Engine;
    let text = String::from_utf8(
        base64::engine::general_purpose::STANDARD
            .decode(SIGNATURE.trim())
            .unwrap(),
    )
    .unwrap();
    let forged = text.replace("file:payload.bin", "file:evil.bin");
    assert_ne!(forged, text);
    let forged = base64::engine::general_purpose::STANDARD.encode(forged);
    assert!(verify_tauri_signature(PUBKEY, &forged, PAYLOAD).is_err());
}

#[test]
fn truncated_signatures_are_rejected_not_panicked_on() {
    for cut in [0, 10, 60, SIGNATURE.trim().len() - 4] {
        let short = &SIGNATURE.trim()[..cut];
        assert!(
            verify_tauri_signature(PUBKEY, short, PAYLOAD).is_err(),
            "cut {cut}"
        );
    }
}
