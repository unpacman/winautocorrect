//! Adversarial / property tests for the security-critical parsers in `ac-storage`
//! (encrypted export envelope, KDF bounds, `safe_join`). No test may panic, hang, or
//! allocate unbounded memory on hostile input.

use ac_storage::{decrypt_export, encrypt_export, safe_join, EncryptedEnvelope, KdfParams};
use base64::Engine;
use proptest::prelude::*;
use std::path::Path;

const PW: &str = "correct horse";

fn cheap_kdf() -> KdfParams {
    // Smallest cost the validator accepts; keeps the many-mutation tests fast.
    KdfParams {
        algorithm: "argon2id".into(),
        m_cost_kib: 8 * 1024,
        t_cost: 1,
        p_cost: 1,
    }
}

fn valid_envelope() -> EncryptedEnvelope {
    encrypt_export(b"{\"secret\":\"dictionary\"}", PW, cheap_kdf())
        .expect("encrypt with cheap but valid params")
}

fn b64d(s: &str) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD
        .decode(s)
        .expect("b64")
}

fn b64e(v: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(v)
}

#[test]
fn roundtrip_baseline_for_mutation_tests() {
    let env = valid_envelope();
    assert_eq!(
        decrypt_export(&env, PW).expect("decrypt"),
        b"{\"secret\":\"dictionary\"}"
    );
}

#[test]
fn every_header_field_is_authenticated_or_validated() {
    let base = valid_envelope();
    let mut cases: Vec<(&str, EncryptedEnvelope)> = Vec::new();
    let mut e = base.clone();
    e.kdf.t_cost += 1;
    cases.push(("t_cost changed", e));
    let mut e = base.clone();
    e.kdf.m_cost_kib += 1024;
    cases.push(("m_cost changed", e));
    let mut e = base.clone();
    e.kdf.p_cost += 1;
    cases.push(("p_cost changed", e));
    let mut e = base.clone();
    e.version += 1;
    cases.push(("version changed", e));
    let mut e = base.clone();
    e.cipher = "aes-256-gcm".into();
    cases.push(("cipher changed", e));
    let mut e = base.clone();
    e.magic = "NOTACENC".into();
    cases.push(("magic changed", e));
    let mut e = base.clone();
    e.kdf.algorithm = "argon2i".into();
    cases.push(("algorithm changed", e));
    for (name, env) in cases {
        assert!(decrypt_export(&env, PW).is_err(), "{name} must be rejected");
    }
}

#[test]
fn hostile_kdf_parameters_are_rejected_before_any_hashing() {
    let base = valid_envelope();
    for (m, t, p) in [
        (u32::MAX, 1, 1),
        (1, 1, 1),
        (8 * 1024, u32::MAX, 1),
        (8 * 1024, 0, 1),
        (8 * 1024, 1, 0),
        (8 * 1024, 1, u32::MAX),
        (0, 0, 0),
    ] {
        let mut e = base.clone();
        e.kdf.m_cost_kib = m;
        e.kdf.t_cost = t;
        e.kdf.p_cost = p;
        let start = std::time::Instant::now();
        assert!(decrypt_export(&e, PW).is_err());
        assert!(
            start.elapsed() < std::time::Duration::from_secs(2),
            "params ({m},{t},{p}) must be rejected fast, not hashed"
        );
    }
}

#[test]
fn tampered_ciphertext_nonce_salt_and_wrong_password_fail() {
    let base = valid_envelope();
    let mut ct = b64d(&base.ciphertext_b64);
    for i in [0, ct.len() / 2, ct.len() - 1] {
        let mut e = base.clone();
        ct[i] ^= 0x01;
        e.ciphertext_b64 = b64e(&ct);
        assert!(decrypt_export(&e, PW).is_err());
        ct[i] ^= 0x01;
    }
    let mut e = base.clone();
    e.nonce_b64 = b64e(&b64d(&base.nonce_b64)[..11]);
    assert!(decrypt_export(&e, PW).is_err(), "short nonce");
    let mut e = base.clone();
    e.salt_b64 = b64e(&b64d(&base.salt_b64)[..4]);
    assert!(decrypt_export(&e, PW).is_err(), "short salt");
    let mut e = base.clone();
    e.ciphertext_b64 = String::new();
    assert!(decrypt_export(&e, PW).is_err(), "empty ciphertext");
    let mut e = base.clone();
    e.ciphertext_b64 = "!!!not base64!!!".into();
    assert!(decrypt_export(&e, PW).is_err());
    assert!(decrypt_export(&base, "wrong password").is_err());
    assert!(decrypt_export(&base, "").is_err());
}

#[test]
fn encrypting_twice_never_reuses_salt_or_nonce() {
    let a = valid_envelope();
    let b = valid_envelope();
    assert_ne!(a.salt_b64, b.salt_b64);
    assert_ne!(a.nonce_b64, b.nonce_b64);
    assert_ne!(a.ciphertext_b64, b.ciphertext_b64);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn arbitrary_bytes_never_panic_as_envelope(bytes in proptest::collection::vec(any::<u8>(), 0..2048)) {
        if let Ok(env) = serde_json::from_slice::<EncryptedEnvelope>(&bytes) {
            let _ = decrypt_export(&env, "pw");
        }
    }

    #[test]
    fn arbitrary_field_values_never_panic(
        salt in "\\PC{0,64}", nonce in "\\PC{0,64}", ct in "\\PC{0,256}",
        m in any::<u32>(), t in any::<u32>(), p in any::<u32>()
    ) {
        let env = EncryptedEnvelope {
            magic: "ACENC1".into(),
            version: 1,
            cipher: "chacha20-poly1305".into(),
            kdf: KdfParams { algorithm: "argon2id".into(), m_cost_kib: m, t_cost: t, p_cost: p },
            salt_b64: salt,
            nonce_b64: nonce,
            ciphertext_b64: ct,
        };
        let _ = decrypt_export(&env, "pw");
    }

    #[test]
    fn safe_join_never_escapes_base(rel in "\\PC{0,60}") {
        let base = Path::new("/portable/root");
        if let Ok(p) = safe_join(base, &rel) {
            prop_assert!(p.starts_with(base), "{rel:?} -> {p:?}");
            prop_assert!(!p.components().any(|c| matches!(c, std::path::Component::ParentDir)));
        }
    }

    #[test]
    fn safe_join_traversal_atoms_never_escape(parts in proptest::collection::vec(
        prop_oneof![Just(".."), Just("."), Just("a"), Just("b.txt"), Just(""), Just("CON"),
                    Just("c:"), Just("\\\\server"), Just("..."), Just("x "), Just("nul.txt")], 0..8)) {
        let base = Path::new("/portable/root");
        for sep in ["/", "\\"] {
            let rel = parts.join(sep);
            if let Ok(p) = safe_join(base, &rel) {
                prop_assert!(p.starts_with(base));
                prop_assert!(!p.components().any(|c| matches!(c, std::path::Component::ParentDir)));
            }
        }
    }
}

#[test]
fn safe_join_known_attack_strings_are_rejected() {
    let base = Path::new("/portable/root");
    for bad in [
        "..",
        "../etc/passwd",
        "..\\..\\Windows\\System32",
        "a/../../b",
        "/abs/path",
        "C:\\Windows\\win.ini",
        "C:win.ini",
        "\\\\server\\share\\f",
        "\\\\?\\C:\\x",
        "file.txt:hidden_stream",
        "CON",
        "nul.txt",
        "COM1",
        "LPT9.log",
        "trailingdot.",
        "trailingspace ",
        "bad|name",
        "bad?name",
        "ctl\u{1}char",
        "nul\0byte",
        "",
    ] {
        assert!(safe_join(base, bad).is_err(), "{bad:?} must be rejected");
    }
    assert!(safe_join(base, "Dictionaries/Languages/en-US.acpack").is_ok());
}
