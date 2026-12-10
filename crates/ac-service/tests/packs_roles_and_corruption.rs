//! Regression tests for (a) pack roles (selectable language vs auxiliary protect-only tier) and
//! (b) behaviour on malformed / truncated / corrupted / hostile packs: rejection, diagnostics,
//! no partial state, previously valid packs stay usable, recovery works.

use ac_core::CorrectionRule;
use ac_dictpack::{write_pack, CompressionCodec, MultiPackManager, PackMetadata};
use ac_service::{AppService, PackRole};
use ac_storage::PortablePaths;
use std::path::{Path, PathBuf};

fn shipped(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../Dictionaries")
        .join(rel)
}

const WORDS: [&str; 6] = ["the", "ten", "cat", "hello", "application", "dictionary"];

fn small_pack(path: &Path, code: &str, protect_only: bool) -> Vec<u8> {
    let vocab: Vec<(String, u32)> = WORDS
        .iter()
        .enumerate()
        .map(|(i, w)| ((*w).to_string(), 10_000 - i as u32))
        .collect();
    let rules = vec![CorrectionRule::new("r1", "teh", "the")];
    let meta = PackMetadata {
        language_code: code.into(),
        display_name: format!("Test {code}"),
        pack_version: "1".into(),
        license: "MIT".into(),
        sources: vec![],
        total_vocab_words: vocab.len(),
        total_rules: rules.len(),
        total_bigrams: 0,
        total_homograph_guards: 0,
    };
    write_pack(
        path,
        &meta,
        CompressionCodec::Zlib,
        &vocab,
        &rules,
        &[],
        &[],
    )
    .expect("write");
    let _ = protect_only; // role comes from the header flag set by the shipped builders
    std::fs::read(path).expect("read")
}

fn root_with_shipped(dir: &Path, with: &[&str]) -> PortablePaths {
    let langs = dir.join("Dictionaries/Languages");
    std::fs::create_dir_all(&langs).expect("mk");
    for c in with {
        std::fs::copy(
            shipped(&format!("Languages/{c}.acpack")),
            langs.join(format!("{c}.acpack")),
        )
        .expect("copy shipped");
    }
    PortablePaths::from_root(dir)
}

#[test]
fn auxiliary_packs_are_not_listed_as_languages_and_know_their_parent() {
    let d = tempfile::tempdir().expect("tmp");
    let paths = root_with_shipped(d.path(), &["en-US", "hi-Latn", "hi-Latn-ext"]);
    let svc = AppService::open(paths).expect("open");

    let langs: Vec<String> = svc.language_packs().into_iter().map(|l| l.0).collect();
    assert_eq!(
        langs,
        vec!["en-US", "hi-Latn"],
        "only real languages: {langs:?}"
    );

    let aux = svc.auxiliary_packs();
    assert_eq!(aux.len(), 1, "{aux:?}");
    assert_eq!(aux[0].code, "hi-Latn-ext");
    assert_eq!(aux[0].role, PackRole::Auxiliary);
    assert_eq!(aux[0].parent_language.as_deref(), Some("hi-Latn"));

    // the auxiliary tier still protects words (valid) although it is not a language
    let all = svc.loaded_pack_infos();
    assert_eq!(all.len(), 3);
    assert!(all.iter().filter(|i| i.role == PackRole::Language).count() == 2);
    assert!(svc.dict_packs_valid("hello"));

    // agents and CLI see the same split
    use ac_mcp::agent::AgentHost;
    let st = AgentHost::status(svc.as_ref());
    assert_eq!(st["languages"].as_array().expect("langs").len(), 2);
    assert_eq!(st["auxiliary_packs"][0]["extends"], "hi-Latn");
}

#[test]
fn unloading_a_language_unloads_its_auxiliary_packs_only() {
    let d = tempfile::tempdir().expect("tmp");
    let paths = root_with_shipped(d.path(), &["en-US", "hi-Latn", "hi-Latn-ext"]);
    let svc = AppService::open(paths).expect("open");
    assert!(svc.unload_language_pack("hi-Latn"));
    assert_eq!(svc.loaded_language_packs(), vec!["en-US"]);
    assert!(svc.auxiliary_packs().is_empty());
    assert!(svc.dict_packs_valid("hello"), "English untouched");
}

#[test]
fn hinglish_pack_metadata_is_mit_everywhere() {
    for rel in [
        "Languages/hi-Latn.acpack",
        "Languages/hi-Latn-ext.acpack",
        "Optional/hi-Latn-ambig.acpack",
    ] {
        let m = ac_dictpack::LazyDictPack::open(shipped(rel), 64 * 1024).expect("open");
        assert_eq!(m.metadata().license, "MIT", "{rel}");
    }
    for rel in ["hi-Latn", "hi-Latn-ext", "hi-Latn-ambig"] {
        let p = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../datasets")
            .join(rel)
            .join("source.json");
        let j: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(p).expect("src")).expect("json");
        assert_eq!(j["metadata"]["license"], "MIT", "{rel}");
    }
}

#[test]
fn malformed_packs_are_rejected_without_disturbing_loaded_packs() {
    let d = tempfile::tempdir().expect("tmp");
    let good_path = d.path().join("en-test.acpack");
    let good = small_pack(&good_path, "en-test", false);
    let mgr = MultiPackManager::new();
    mgr.mount(&good_path, 64 * 1024).expect("mount good");
    assert!(mgr.is_valid_in_any_pack("hello"));

    let mut cases: Vec<(String, Vec<u8>)> = vec![
        ("empty".into(), vec![]),
        ("three bytes".into(), good[..3].to_vec()),
        (
            "text garbage".into(),
            b"this is not an acpack at all".repeat(20),
        ),
        ("zeros".into(), vec![0u8; 4096]),
        ("header only".into(), good[..12.min(good.len())].to_vec()),
    ];
    for cut in [13usize, 20, 40, good.len() / 2, good.len() - 1] {
        cases.push((
            format!("truncated at {cut}"),
            good[..cut.min(good.len() - 1)].to_vec(),
        ));
    }
    for i in 0..12 {
        let mut b = good.clone();
        b[i] ^= 0xFF;
        cases.push((format!("header byte {i} flipped"), b));
    }
    let mut trailing = good.clone();
    trailing.extend_from_slice(&[0xAB; 64]);

    for (name, bytes) in cases {
        let p = d.path().join("bad.acpack");
        std::fs::write(&p, &bytes).expect("w");
        let before = mgr.loaded_languages();
        let r = mgr.mount(&p, 64 * 1024);
        assert!(r.is_err(), "case '{name}' must be rejected, was accepted");
        assert_eq!(
            mgr.loaded_languages(),
            before,
            "case '{name}': state changed"
        );
        for w in WORDS {
            assert!(mgr.is_valid_in_any_pack(w), "case '{name}': '{w}' lost");
        }
        assert!(!mgr.is_valid_in_any_pack("zzzzqqq"));
    }

    // a missing file and a directory are I/O errors, not panics or partial mounts
    assert!(mgr.mount(d.path().join("nope.acpack"), 64 * 1024).is_err());
    assert!(mgr.mount(d.path(), 64 * 1024).is_err());
    assert_eq!(mgr.loaded_languages(), vec!["en-test"]);

    // trailing junk after a complete pack must not corrupt answers (accepted or rejected)
    let p = d.path().join("trailing.acpack");
    std::fs::write(&p, &trailing).expect("w");
    let m2 = MultiPackManager::new();
    if m2.mount(&p, 64 * 1024).is_ok() {
        for w in WORDS {
            assert!(m2.is_valid_in_any_pack(w));
        }
    }
}

#[test]
fn corrupt_shard_payload_is_detected_never_answers_wrongly_and_does_not_poison_cache() {
    let d = tempfile::tempdir().expect("tmp");
    let p = d.path().join("en-test.acpack");
    let good = small_pack(&p, "en-test", false);
    let other = d.path().join("other.acpack");
    small_pack(&other, "xx-other", false);

    // Corrupt the tail (shard data) of one pack.
    let mut bad = good.clone();
    let n = bad.len();
    for i in (64..n).step_by(5) {
        bad[i] ^= 0x5A; // spray corruption over the directory/shard area
    }
    std::fs::write(&p, &bad).expect("w");

    let mgr = MultiPackManager::new();
    mgr.mount(&other, 64 * 1024).expect("mount other");
    // The index may still open (corruption is in a shard); shard reads must then fail the CRC.
    if mgr.mount(&p, 64 * 1024).is_ok() {
        let lp = ac_dictpack::LazyDictPack::open(&p, 64 * 1024).expect("open");
        let mut errors = 0;
        for w in WORDS {
            match lp.lookup_word_frequency(w) {
                Err(_) => errors += 1,
                Ok(Some(f)) => assert!(f > 0),
                Ok(None) => {}
            }
        }
        // repeated lookups stay consistent (a failed shard is not cached as valid/empty)
        let mut errors2 = 0;
        for w in WORDS {
            if lp.lookup_word_frequency(w).is_err() {
                errors2 += 1;
            }
        }
        assert_eq!(
            errors, errors2,
            "failure must be repeatable, not cached away"
        );
        assert!(errors > 0, "tail corruption must be detected");
    }
    // The independent healthy pack keeps working either way.
    for w in WORDS {
        assert!(mgr.is_valid_in_any_pack(w));
    }
}

#[test]
fn service_startup_survives_corrupt_packs_logs_them_and_recovers_after_repair() {
    let d = tempfile::tempdir().expect("tmp");
    let paths = root_with_shipped(d.path(), &["en-US", "hi-Latn"]);
    let langs = d.path().join("Dictionaries/Languages");
    std::fs::write(langs.join("broken-empty.acpack"), b"").expect("w");
    std::fs::write(langs.join("broken-junk.acpack"), vec![0xFFu8; 2048]).expect("w");
    let mut trunc = std::fs::read(shipped("Languages/hi-Latn-ext.acpack")).expect("r");
    trunc.truncate(trunc.len() / 2);
    std::fs::write(langs.join("hi-Latn-ext.acpack"), &trunc).expect("w");

    let svc = AppService::open(paths.clone()).expect("service must open despite corrupt packs");
    let langs_loaded: Vec<String> = svc.language_packs().into_iter().map(|l| l.0).collect();
    assert_eq!(langs_loaded, vec!["en-US", "hi-Latn"]);
    assert!(
        svc.auxiliary_packs().is_empty(),
        "truncated aux pack must not be mounted"
    );
    assert!(svc.dict_packs_valid("hello"), "healthy packs still serve");
    assert_eq!(
        svc.analyze_lab_text("teh", None).corrected_text,
        "the",
        "engine keeps correcting"
    );

    // Always-on problem list (diagnostics log is opt-in and off by default).
    let problems = svc.pack_problems();
    assert_eq!(
        problems.len(),
        3,
        "one entry per rejected pack: {problems:?}"
    );
    assert!(problems
        .iter()
        .any(|e| e.starts_with("hi-Latn-ext.acpack:")));
    assert!(problems
        .iter()
        .all(|e| e.contains(".acpack: ") && e.len() > 20));
    use ac_mcp::agent::AgentHost;
    assert_eq!(
        AgentHost::status(svc.as_ref())["pack_problems"]
            .as_array()
            .expect("arr")
            .len(),
        3
    );

    // Repair (restore the genuine file) and reopen: the auxiliary pack is mounted again.
    std::fs::copy(
        shipped("Languages/hi-Latn-ext.acpack"),
        langs.join("hi-Latn-ext.acpack"),
    )
    .expect("repair");
    std::fs::remove_file(langs.join("broken-empty.acpack")).expect("rm");
    std::fs::remove_file(langs.join("broken-junk.acpack")).expect("rm");
    let svc2 = AppService::open(paths).expect("reopen");
    assert_eq!(svc2.auxiliary_packs().len(), 1);
    assert!(svc2.pack_problems().is_empty());
}

#[test]
fn mounting_a_corrupt_pack_through_the_service_keeps_the_existing_one() {
    let d = tempfile::tempdir().expect("tmp");
    let paths = root_with_shipped(d.path(), &["en-US"]);
    let svc = AppService::open(paths).expect("open");
    let before = svc.loaded_language_packs();
    let bad = d.path().join("bad.acpack");
    std::fs::write(&bad, b"ACPK1 but not really").expect("w");
    assert!(svc.mount_language_pack(&bad).is_err());
    assert_eq!(svc.loaded_language_packs(), before);
    assert!(svc.dict_packs_valid("hello"));
}

#[test]
fn concurrent_mount_unload_and_lookups_never_panic_or_lose_the_stable_pack() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    let d = tempfile::tempdir().expect("tmp");
    let stable = d.path().join("stable.acpack");
    let churn = d.path().join("churn.acpack");
    let bad = d.path().join("bad.acpack");
    small_pack(&stable, "xx-stable", false);
    small_pack(&churn, "yy-churn", false);
    std::fs::write(&bad, b"corrupt").expect("w");
    let mgr = Arc::new(MultiPackManager::new());
    mgr.mount(&stable, 64 * 1024).expect("mount");
    let stop = Arc::new(AtomicBool::new(false));
    let mut readers = vec![];
    for _ in 0..4 {
        let (m, s) = (mgr.clone(), stop.clone());
        readers.push(std::thread::spawn(move || {
            let mut n = 0u32;
            while !s.load(Ordering::Relaxed) {
                for w in WORDS {
                    assert!(m.is_valid_in_any_pack(w), "stable pack word '{w}' vanished");
                }
                let _ = m.all_pack_info();
                n += 1;
            }
            n
        }));
    }
    for _ in 0..300 {
        let _ = mgr.mount(&churn, 64 * 1024);
        let _ = mgr.mount(&bad, 64 * 1024);
        mgr.unload("yy-churn");
        mgr.unload("nonexistent");
    }
    stop.store(true, Ordering::Relaxed);
    for r in readers {
        assert!(r.join().expect("reader must not panic") > 0);
    }
    assert_eq!(mgr.loaded_languages(), vec!["xx-stable"]);
}
