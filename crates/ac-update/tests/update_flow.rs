use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use ac_core::CorrectionRule;
use ac_dictpack::{write_pack, CompressionCodec, LazyDictPack, PackMetadata};
use ac_update::{url_allowed, LangOutcome, Transport, UpdateError, UpdateStore, Updater};
use base64::Engine;
use ed25519_dalek::{Signer, SigningKey};
use sha2::{Digest, Sha256};

const MANIFEST_URL: &str = "https://updates.example.org/manifest.json";

struct Mock(Mutex<HashMap<String, Vec<u8>>>);
impl Mock {
    fn new() -> Self {
        Self(Mutex::new(HashMap::new()))
    }
    fn put(&self, url: &str, body: Vec<u8>) {
        self.0.lock().expect("lock").insert(url.to_string(), body);
    }
}
impl Transport for Mock {
    fn get(&self, url: &str, max: usize) -> Result<Vec<u8>, UpdateError> {
        let b = self
            .0
            .lock()
            .expect("lock")
            .get(url)
            .cloned()
            .ok_or_else(|| UpdateError::Network(format!("404 {url}")))?;
        if b.len() > max {
            return Err(UpdateError::Network("body exceeds limit".into()));
        }
        Ok(b)
    }
}

fn key(seed: u8) -> SigningKey {
    SigningKey::from_bytes(&[seed; 32])
}
fn b64(b: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(b)
}
fn pubkey(k: &SigningKey) -> String {
    b64(k.verifying_key().as_bytes())
}

fn meta(code: &str, ver: &str, lic: &str) -> PackMetadata {
    PackMetadata {
        language_code: code.into(),
        display_name: "T".into(),
        pack_version: ver.into(),
        license: lic.into(),
        sources: vec!["unit-test".into()],
        ..Default::default()
    }
}

fn rule(src: &str, rep: &str) -> CorrectionRule {
    CorrectionRule::new(format!("t:{src}"), src, rep)
}

fn write(
    path: &Path,
    m: &PackMetadata,
    vocab: &[(&str, u32)],
    rules: &[CorrectionRule],
    bg: &[(&str, &str, u32)],
) {
    let v: Vec<(String, u32)> = vocab.iter().map(|(w, f)| (w.to_string(), *f)).collect();
    let b: Vec<(String, String, u32)> = bg
        .iter()
        .map(|(a, c, f)| (a.to_string(), c.to_string(), *f))
        .collect();
    write_pack(
        path,
        m,
        CompressionCodec::Zlib,
        &v,
        rules,
        &b,
        &["bus".to_string()],
    )
    .expect("write");
}

struct Env {
    _d: tempfile::TempDir,
    root: PathBuf,
    shipped: PathBuf,
    store: UpdateStore,
    mock: Mock,
    sk: SigningKey,
}

fn env() -> Env {
    let d = tempfile::tempdir().expect("tmp");
    let root = d.path().to_path_buf();
    let shipped = root.join("Dictionaries/Languages/en-US.acpack");
    std::fs::create_dir_all(shipped.parent().expect("p")).expect("mk");
    write(
        &shipped,
        &meta("en-US", "0", "MIT"),
        &[("hello", 100), ("world", 90), ("keepme", 5)],
        &[rule("teh", "the"), rule("oldrule", "hello")],
        &[("hello", "world", 7)],
    );
    Env {
        store: UpdateStore::new(&root),
        _d: d,
        root,
        shipped,
        mock: Mock::new(),
        sk: key(7),
    }
}

/// Builds an incoming pack, serves it, and serves a signed manifest. Returns the manifest URL.
fn publish(e: &Env, rev: u64, pack: &Path, extra: &str, sig_key: &SigningKey, tamper: bool) {
    let bytes = std::fs::read(pack).expect("read");
    let sha: String = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let manifest = format!(
        r#"{{"format":1,"generated_at":"2026-11-29","languages":[{{"code":"en-US","revision":{rev},"pack_url":"en-US-r{rev}.acpack","sha256":"{sha}","size_bytes":{},"license":"MIT","sources":["srv"]{extra}}}]}}"#,
        bytes.len()
    );
    let sig = b64(&sig_key.sign(manifest.as_bytes()).to_bytes());
    let served = if tamper {
        manifest.replace("2026-11-29", "2026-11-30")
    } else {
        manifest
    };
    e.mock.put(MANIFEST_URL, served.into_bytes());
    e.mock.put(&format!("{MANIFEST_URL}.sig"), sig.into_bytes());
    e.mock.put(
        &format!("https://updates.example.org/en-US-r{rev}.acpack"),
        bytes,
    );
}

fn run(e: &Env, keys: &[String]) -> Result<ac_update::UpdateReport, UpdateError> {
    let shipped = e.shipped.clone();
    Updater {
        store: &e.store,
        transport: &e.mock,
        trusted_keys: keys,
        allow_loopback_http: false,
    }
    .run(
        MANIFEST_URL,
        &move |c| (c == "en-US").then(|| shipped.clone()),
        1_800_000_000,
        None,
        false,
    )
}

fn incoming(e: &Env, name: &str, vocab: &[(&str, u32)], rules: &[CorrectionRule]) -> PathBuf {
    let p = e.root.join(name);
    write(
        &p,
        &meta("en-US", "9", "MIT"),
        vocab,
        rules,
        &[("good", "morning", 3)],
    );
    p
}

#[test]
fn signed_update_is_additive_validated_and_keeps_old_data() {
    let e = env();
    let pack = incoming(
        &e,
        "in.acpack",
        &[("fresh", 50), ("hello", 999), ("bad1word", 5), ("ok", 4)],
        &[
            rule("freshh", "fresh"),
            rule("hello", "world"),    // source is a valid word -> dropped
            rule("zzz", "fre\u{1}sh"), // control char -> rejected
        ],
    );
    publish(&e, 5, &pack, "", &e.sk, false);
    let rep = run(&e, &[pubkey(&e.sk)]).expect("update");
    let LangOutcome::Updated {
        from,
        to,
        words_added,
        rules_added,
        rejected_entries,
        ..
    } = rep.outcomes[0].1.clone()
    else {
        panic!("{rep:?}");
    };
    assert_eq!((from, to), (0, 5));
    assert!(
        words_added >= 2 && rules_added == 1 && rejected_entries >= 2,
        "{:?}",
        rep.outcomes
    );

    let (rev, path) = e.store.active_pack("en-US").expect("active");
    assert_eq!(rev, 5);
    let merged = LazyDictPack::open(&path, 1 << 20)
        .expect("open")
        .dump_all()
        .expect("dump");
    let words: HashMap<_, _> = merged.vocab.iter().cloned().collect();
    assert!(
        words.contains_key("keepme") && words.contains_key("world"),
        "old words survive"
    );
    assert!(
        words.contains_key("fresh") && words.contains_key("ok"),
        "new words added"
    );
    assert!(
        (words["hello"] as f64 - 999.0).abs() / 999.0 <= 0.05,
        "frequency merges by max (v3 1-byte log frequency, <= 5 % error): {}",
        words["hello"]
    );
    assert!(
        !words.contains_key("bad1word"),
        "malformed entries never install"
    );
    let srcs: Vec<_> = merged.rules.iter().map(|r| r.source.as_str()).collect();
    assert!(srcs.contains(&"teh") && srcs.contains(&"oldrule") && srcs.contains(&"freshh"));
    assert!(!srcs.contains(&"hello") && !srcs.contains(&"zzz"));
    assert!(
        merged
            .bigrams
            .iter()
            .any(|(a, b, _)| a == "hello" && b == "world"),
        "old bigram kept"
    );
    assert!(merged
        .bigrams
        .iter()
        .any(|(a, b, _)| a == "good" && b == "morning"));
    // the shipped pack file is untouched
    assert!(LazyDictPack::open(&e.shipped, 1 << 20)
        .expect("open")
        .lookup_word_frequency("fresh")
        .expect("l")
        .is_none());

    // same revision again: up to date, no new files
    assert_eq!(
        run(&e, &[pubkey(&e.sk)]).expect("again").outcomes[0].1,
        LangOutcome::UpToDate { revision: 5 }
    );
}

#[test]
fn signature_failures_install_nothing() {
    let e = env();
    let pack = incoming(&e, "in.acpack", &[("fresh", 5)], &[]);
    // wrong signer
    publish(&e, 5, &pack, "", &key(9), false);
    assert!(matches!(
        run(&e, &[pubkey(&e.sk)]),
        Err(UpdateError::Signature(_))
    ));
    // tampered manifest after signing
    publish(&e, 5, &pack, "", &e.sk, true);
    assert!(matches!(
        run(&e, &[pubkey(&e.sk)]),
        Err(UpdateError::Signature(_))
    ));
    // no trusted key configured -> refuses to run at all
    publish(&e, 5, &pack, "", &e.sk, false);
    assert!(matches!(run(&e, &[]), Err(UpdateError::NotConfigured(_))));
    // garbage keys / signatures
    assert!(run(&e, &["not-base64!!".into()]).is_err());
    assert!(e.store.active_pack("en-US").is_none());
}

#[test]
fn hash_size_language_and_licence_mismatches_are_rejected() {
    let e = env();
    let pack = incoming(&e, "in.acpack", &[("fresh", 5)], &[]);
    publish(&e, 5, &pack, "", &e.sk, false);
    // corrupt the served pack: size same, bytes different
    let mut bytes = std::fs::read(&pack).expect("r");
    let n = bytes.len() - 5;
    bytes[n] ^= 0xFF;
    e.mock
        .put("https://updates.example.org/en-US-r5.acpack", bytes);
    let r = run(&e, &[pubkey(&e.sk)]).expect("run");
    assert!(
        matches!(&r.outcomes[0].1, LangOutcome::Failed(m) if m.contains("SHA-256")),
        "{r:?}"
    );

    // pack claims another language
    let wrong = e.root.join("wrong.acpack");
    write(
        &wrong,
        &meta("hi-Latn", "9", "MIT"),
        &[("fresh", 5)],
        &[],
        &[],
    );
    publish(&e, 6, &wrong, "", &e.sk, false);
    let r = run(&e, &[pubkey(&e.sk)]).expect("run");
    assert!(
        matches!(&r.outcomes[0].1, LangOutcome::Failed(m) if m.contains("language")),
        "{r:?}"
    );

    // pack licence differs from the signed manifest
    let lic = e.root.join("lic.acpack");
    write(
        &lic,
        &meta("en-US", "9", "GPL-3.0"),
        &[("fresh", 5)],
        &[],
        &[],
    );
    publish(&e, 7, &lic, "", &e.sk, false);
    let r = run(&e, &[pubkey(&e.sk)]).expect("run");
    assert!(
        matches!(&r.outcomes[0].1, LangOutcome::Failed(m) if m.contains("licence")),
        "{r:?}"
    );

    // share-alike licence in the manifest without the community flag: manifest invalid
    let man = br#"{"format":1,"generated_at":"x","languages":[{"code":"en-US","revision":9,"pack_url":"a","sha256":"0000000000000000000000000000000000000000000000000000000000000000","size_bytes":10,"license":"CC-BY-SA-4.0"}]}"#;
    assert!(ac_update::Manifest::parse(man).is_err());
    assert!(
        e.store.active_pack("en-US").is_none(),
        "nothing was installed by any failure"
    );
    let leftovers: Vec<_> = std::fs::read_dir(e.store.dir())
        .map(|rd| rd.flatten().map(|x| x.file_name()).collect())
        .unwrap_or_default();
    assert!(
        leftovers
            .iter()
            .all(|n: &std::ffi::OsString| !n.to_string_lossy().ends_with(".tmp")),
        "{leftovers:?}"
    );
}

#[test]
fn removed_words_and_rollback_work() {
    let e = env();
    let p5 = incoming(&e, "r5.acpack", &[("fresh", 5)], &[]);
    publish(&e, 5, &p5, r#","removed_words":["keepme"]"#, &e.sk, false);
    run(&e, &[pubkey(&e.sk)]).expect("r5");
    let (_, path) = e.store.active_pack("en-US").expect("active");
    let words: Vec<_> = LazyDictPack::open(&path, 1 << 20)
        .expect("o")
        .dump_all()
        .expect("d")
        .vocab
        .into_iter()
        .map(|(w, _)| w)
        .collect();
    assert!(
        !words.contains(&"keepme".to_string()) && words.contains(&"world".to_string()),
        "only explicitly retired words go"
    );

    let p6 = incoming(&e, "r6.acpack", &[("newer", 5)], &[]);
    publish(&e, 6, &p6, "", &e.sk, false);
    run(&e, &[pubkey(&e.sk)]).expect("r6");
    assert_eq!(e.store.active_pack("en-US").expect("a").0, 6);
    assert_eq!(e.store.rollback("en-US").expect("rb"), 5);
    assert_eq!(e.store.active_pack("en-US").expect("a").0, 5);
    assert_eq!(
        e.store.rollback("en-US").expect("rb back"),
        6,
        "rollback is itself reversible"
    );
    e.store.clear("en-US").expect("clear");
    assert!(
        e.store.active_pack("en-US").is_none(),
        "clear falls back to the shipped pack"
    );
}

#[test]
fn download_failure_leaves_state_untouched() {
    let e = env();
    let pack = incoming(&e, "in.acpack", &[("fresh", 5)], &[]);
    publish(&e, 5, &pack, "", &e.sk, false);
    e.mock
        .0
        .lock()
        .expect("l")
        .remove("https://updates.example.org/en-US-r5.acpack");
    let r = run(&e, &[pubkey(&e.sk)]).expect("run");
    assert!(matches!(r.outcomes[0].1, LangOutcome::Failed(_)));
    assert!(e.store.active_pack("en-US").is_none());
}

#[test]
fn url_policy_is_https_only_with_loopback_test_exception() {
    for ok in [
        "https://a.b/c",
        "https://raw.githubusercontent.com/x/y/m.json",
    ] {
        assert!(url_allowed(ok, false), "{ok}");
    }
    for bad in [
        "http://a.b/c",
        "ftp://a.b/c",
        "https://",
        "https:///x",
        "https://u:p@a.b/c",
        "file:///etc/passwd",
        "https://a.b/c d",
        "javascript:alert(1)",
        "http://127.0.0.1/x",
    ] {
        assert!(!url_allowed(bad, false), "{bad}");
    }
    assert!(url_allowed("http://127.0.0.1:8080/x", true));
    assert!(url_allowed("http://localhost/x", true));
    assert!(!url_allowed("http://evil.com/x", true));
    assert!(!url_allowed("http://127.0.0.1.evil.com/x", true));
}

#[cfg(feature = "http")]
#[test]
fn real_http_transport_enforces_size_limit_against_a_local_server() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let t = std::thread::spawn(move || {
        for _ in 0..3 {
            let (mut s, _) = listener.accept().expect("accept");
            let mut buf = [0u8; 2048];
            let n = s.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let body: Vec<u8> = if req.contains("GET /big") {
                vec![b'x'; 5000]
            } else {
                b"hello".to_vec()
            };
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = s.write_all(head.as_bytes());
            let _ = s.write_all(&body);
        }
    });
    let tr = ac_update::UreqTransport {
        allow_loopback_http: true,
    };
    assert_eq!(
        tr.get(&format!("http://127.0.0.1:{port}/ok"), 100)
            .expect("get"),
        b"hello"
    );
    assert!(
        tr.get(&format!("http://127.0.0.1:{port}/big"), 100)
            .is_err(),
        "oversized body must be refused"
    );
    // https-only transport refuses plain http outright (no connection made)
    let strict = ac_update::UreqTransport::new();
    assert!(strict
        .get(&format!("http://127.0.0.1:{port}/ok"), 100)
        .is_err());
    let _ = tr.get(&format!("http://127.0.0.1:{port}/ok"), 100); // unblock the 3rd accept
    t.join().expect("server thread");
}

#[test]
fn python_signed_manifest_verifies_in_rust() {
    // Fixtures produced by scripts/publish_update.py (cryptography/Ed25519): proves the two
    // implementations agree on key format, signature format and the signed bytes.
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let manifest = std::fs::read(dir.join("manifest.json")).expect("manifest");
    let sig = std::fs::read_to_string(dir.join("manifest.json.sig")).expect("sig");
    let key = std::fs::read_to_string(dir.join("update_public.b64")).expect("key");
    let m = ac_update::manifest::parse_verified(&manifest, sig.trim(), &[key.trim().to_string()])
        .expect("valid");
    assert_eq!(m.languages[0].code, "hi-Latn");
    assert_eq!(m.languages[0].revision, 2);
    // any single-byte change to the manifest, or a different key, must fail
    let mut bad = manifest.clone();
    bad[20] ^= 1;
    assert!(
        ac_update::manifest::parse_verified(&bad, sig.trim(), &[key.trim().to_string()]).is_err()
    );
    let other = base64::engine::general_purpose::STANDARD
        .encode(SigningKey::from_bytes(&[1; 32]).verifying_key().as_bytes());
    assert!(ac_update::manifest::parse_verified(&manifest, sig.trim(), &[other]).is_err());
}
