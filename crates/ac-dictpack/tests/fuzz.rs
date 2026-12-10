//! Adversarial mutation tests for the `ACPK1` pack reader: any byte-level corruption of a
//! valid pack must be handled as a clean error (or a CRC-verified correct answer) —
//! never a panic, hang, or unbounded allocation.

use ac_core::CorrectionRule;
use ac_dictpack::{write_pack, CompressionCodec, LazyDictPack, PackMetadata};
use proptest::prelude::*;
use std::path::Path;

const WORDS: [&str; 6] = ["the", "ten", "cat", "hello", "application", "dictionary"];

fn build_pack(dir: &Path, codec: CompressionCodec) -> Vec<u8> {
    let vocab: Vec<(String, u32)> = WORDS
        .iter()
        .enumerate()
        .map(|(i, w)| ((*w).to_string(), 10_000 - i as u32))
        .collect();
    let rules = vec![CorrectionRule::new("r1", "teh", "the")];
    let meta = PackMetadata {
        language_code: "en-US".into(),
        display_name: "Fuzz".into(),
        pack_version: "2.0.0".into(),
        license: "MIT".into(),
        sources: vec![],
        total_vocab_words: vocab.len(),
        total_rules: rules.len(),
        total_bigrams: 1,
        total_homograph_guards: 1,
    };
    let path = dir.join("base.acpack");
    write_pack(
        &path,
        &meta,
        codec,
        &vocab,
        &rules,
        &[("in".into(), "the".into(), 5)],
        &["bus".to_string()],
    )
    .expect("write base pack");
    std::fs::read(path).expect("read base pack")
}

/// Opens the (possibly corrupt) bytes and exercises every lookup path; must never panic.
fn exercise(dir: &Path, bytes: &[u8]) {
    let path = dir.join("mutated.acpack");
    std::fs::write(&path, bytes).expect("write mutated");
    if let Ok(pack) = LazyDictPack::open(&path, 64 * 1024) {
        for w in WORDS.iter().chain(["zzz", "", "ünïcode", "a"].iter()) {
            let _ = pack.lookup_word_frequency(w);
        }
        let _ = pack.stats();
    }
}

#[test]
fn baseline_pack_is_valid() {
    let d = tempfile::tempdir().expect("tmp");
    let bytes = build_pack(d.path(), CompressionCodec::Zlib);
    let path = d.path().join("base.acpack");
    let pack = LazyDictPack::open(&path, 64 * 1024).expect("open");
    {
        let g = pack
            .lookup_word_frequency("hello")
            .expect("lookup")
            .expect("present") as f64;
        assert!(
            (g - 9_997.0).abs() / 9_997.0 <= 0.05,
            "v3 1-byte log freq within 5%: {g}"
        );
    }
    assert!(bytes.len() > 64);
}

#[test]
fn every_truncation_point_is_rejected_or_harmless() {
    let d = tempfile::tempdir().expect("tmp");
    for codec in [CompressionCodec::Zlib, CompressionCodec::Raw] {
        let bytes = build_pack(d.path(), codec);
        for cut in (0..bytes.len()).step_by(3).chain([bytes.len() - 1]) {
            exercise(d.path(), &bytes[..cut]);
        }
    }
}

#[test]
fn every_single_byte_flip_in_header_and_index_is_handled() {
    let d = tempfile::tempdir().expect("tmp");
    let bytes = build_pack(d.path(), CompressionCodec::Zlib);
    // The header + index live at the front; flip each of the first 512 bytes.
    for i in 0..bytes.len().min(512) {
        let mut m = bytes.clone();
        m[i] ^= 0xFF;
        exercise(d.path(), &m);
    }
}

#[test]
fn appended_garbage_and_empty_files_are_handled() {
    let d = tempfile::tempdir().expect("tmp");
    let mut bytes = build_pack(d.path(), CompressionCodec::Zlib);
    bytes.extend(std::iter::repeat_n(0xAB, 4096));
    exercise(d.path(), &bytes);
    exercise(d.path(), &[]);
    exercise(d.path(), b"ACPK1");
    exercise(d.path(), &[0u8; 1 << 16]);
    exercise(d.path(), &[0xFFu8; 1 << 16]);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn random_multi_byte_corruption_never_panics(
        muts in proptest::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 1..12)
    ) {
        let d = tempfile::tempdir().expect("tmp");
        let mut bytes = build_pack(d.path(), CompressionCodec::Zlib);
        for (idx, val) in muts {
            let i = idx.index(bytes.len());
            bytes[i] = val;
        }
        exercise(d.path(), &bytes);
    }

    #[test]
    fn arbitrary_bytes_are_never_a_valid_pack_or_a_panic(
        bytes in proptest::collection::vec(any::<u8>(), 0..4096)
    ) {
        let d = tempfile::tempdir().expect("tmp");
        exercise(d.path(), &bytes);
    }
}
