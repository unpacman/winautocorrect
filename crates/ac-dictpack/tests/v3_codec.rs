//! v3 codec: round trips, legacy v2 compatibility, hostile payloads, protect-only packs.
use ac_core::extensions::ExternalDictProvider;
use ac_dictpack::{
    dequantize_freq, quantize_freq, write_pack_with_flags, CompressionCodec, LazyDictPack,
    MultiPackManager, PackMetadata, ACPK_VERSION, ACPK_VERSION_V2,
};
use std::path::Path;

fn meta(code: &str) -> PackMetadata {
    PackMetadata {
        language_code: code.into(),
        display_name: code.into(),
        pack_version: "3.0.0".into(),
        license: "test".into(),
        sources: vec![],
        total_vocab_words: 0,
        total_rules: 0,
        total_bigrams: 0,
        total_homograph_guards: 0,
    }
}

#[test]
fn quantization_is_monotonic_bounded_and_nonzero_preserving() {
    assert_eq!(quantize_freq(0), 0);
    assert_eq!(dequantize_freq(0), 0);
    let mut prev = 0u8;
    for f in [
        1u32,
        2,
        3,
        10,
        100,
        1_000,
        65_535,
        1_000_000,
        252_893_035,
        u32::MAX,
    ] {
        let q = quantize_freq(f);
        assert!(q >= prev && q >= 1, "monotonic and non-zero for {f}");
        prev = q;
        let d = dequantize_freq(q) as f64;
        assert!(
            (d - f as f64).abs() / f as f64 <= 0.05 || f <= 2,
            "f={f} d={d}"
        );
    }
    assert!(quantize_freq(u32::MAX) <= 226);
    for f in 1u32..=16 {
        assert_eq!(
            dequantize_freq(quantize_freq(f)),
            f,
            "small counts are exact"
        );
    }
}

#[test]
fn utf8_front_coding_round_trips_without_splitting_characters() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("u.acpack");
    let mut words: Vec<(String, u32)> = [
        "café",
        "cafés",
        "cafe",
        "naïve",
        "naïveté",
        "über",
        "übermensch",
        "日本",
        "日本語",
    ]
    .iter()
    .map(|w| (w.to_string(), 5000))
    .collect();
    words.push(("a".repeat(40), 7));
    write_pack_with_flags(
        &p,
        &meta("xx"),
        CompressionCodec::Zlib,
        &words,
        &[],
        &[],
        &[],
        0,
    )
    .unwrap();
    let pack = LazyDictPack::open(&p, 64 * 1024).unwrap();
    assert_eq!(pack.version(), ACPK_VERSION);
    for (w, _) in &words {
        assert!(
            pack.lookup_word_frequency(&w.to_lowercase())
                .unwrap()
                .is_some(),
            "{w}"
        );
    }
    assert_eq!(pack.lookup_word_frequency("caf").unwrap(), None);
}

#[test]
fn bigrams_round_trip_deterministically() {
    let d = tempfile::tempdir().unwrap();
    let big: Vec<(String, String, u32)> = (0..300)
        .map(|i| (format!("w{}", i % 17), format!("x{}", i), 100 + i))
        .collect();
    let a = d.path().join("a.acpack");
    let b = d.path().join("b.acpack");
    write_pack_with_flags(
        &a,
        &meta("en-US"),
        CompressionCodec::Zlib,
        &[("the".into(), 9)],
        &[],
        &big,
        &[],
        0,
    )
    .unwrap();
    write_pack_with_flags(
        &b,
        &meta("en-US"),
        CompressionCodec::Zlib,
        &[("the".into(), 9)],
        &[],
        &big,
        &[],
        0,
    )
    .unwrap();
    assert_eq!(
        std::fs::read(&a).unwrap(),
        std::fs::read(&b).unwrap(),
        "v3 writer is deterministic"
    );
    let dump = LazyDictPack::open(&a, 1 << 20).unwrap().dump_all().unwrap();
    assert_eq!(dump.bigrams.len(), 300);
}

#[test]
fn legacy_v2_json_packs_still_open_and_answer() {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/legacy_v2_hi-Latn.acpack");
    let pack = LazyDictPack::open(&p, 256 * 1024).unwrap();
    assert_eq!(pack.version(), ACPK_VERSION_V2);
    assert!(pack.lookup_word_frequency("hai").unwrap().is_some());
    assert!(!pack.is_protect_only());
}

#[test]
fn hostile_v3_payloads_are_rejected_not_panicked() {
    // Build a valid pack, then corrupt shard bytes AND fix the CRC so only the decoder can reject it.
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("h.acpack");
    write_pack_with_flags(
        &p,
        &meta("xx"),
        CompressionCodec::Raw,
        &[("hello".into(), 100), ("help".into(), 100)],
        &[],
        &[],
        &[],
        0,
    )
    .unwrap();
    let clean = std::fs::read(&p).unwrap();
    let meta_len = u32::from_le_bytes(clean[28..32].try_into().unwrap()) as usize;
    let n = u32::from_le_bytes(clean[32..36].try_into().unwrap()) as usize;
    let dir0 = 40 + meta_len;
    for variant in 0..4 {
        let mut b = clean.clone();
        for row in 0..n {
            let r = dir0 + row * 28;
            let off = u64::from_le_bytes(b[r + 4..r + 12].try_into().unwrap()) as usize;
            let len = u32::from_le_bytes(b[r + 16..r + 20].try_into().unwrap()) as usize;
            match variant {
                0 => b[off] = 0xFF, // absurd varint count
                1 => {
                    if len > 3 {
                        b[off + 1] = 200;
                    }
                } // shared prefix longer than previous word
                2 => {
                    if len > 3 {
                        b[off + 2] = 250;
                    }
                } // suffix length beyond payload
                _ => {
                    for x in &mut b[off..off + len] {
                        *x = 0xFF;
                    }
                }
            }
            let crc = {
                let mut h = crc32fast::Hasher::new();
                h.update(&b[off..off + len]);
                h.finalize()
            };
            b[r + 24..r + 28].copy_from_slice(&crc.to_le_bytes());
        }
        let q = d.path().join(format!("h{variant}.acpack"));
        std::fs::write(&q, &b).unwrap();
        let pack = LazyDictPack::open(&q, 64 * 1024).unwrap();
        let _ = pack.lookup_word_frequency("hello"); // must return, never panic
        let _ = pack.lookup_word_frequency("help");
    }
}

#[test]
fn protect_only_pack_protects_words_but_never_supplies_fuzzy_targets() {
    let d = tempfile::tempdir().unwrap();
    let core = d.path().join("core.acpack");
    let ext = d.path().join("core-ext.acpack");
    write_pack_with_flags(
        &core,
        &meta("core"),
        CompressionCodec::Zlib,
        &[("hello".into(), 9000)],
        &[],
        &[],
        &[],
        0,
    )
    .unwrap();
    write_pack_with_flags(
        &ext,
        &meta("core-ext"),
        CompressionCodec::Zlib,
        &[("hellp".into(), 50), ("zebra".into(), 50)],
        &[],
        &[],
        &[],
        ac_dictpack::FLAG_PROTECT_ONLY,
    )
    .unwrap();
    let m = MultiPackManager::new();
    m.mount(&core, 1 << 20).unwrap();
    m.mount(&ext, 1 << 20).unwrap();
    assert!(
        m.is_valid_in_any_pack("hellp"),
        "protect-only words are valid"
    );
    assert!(m.is_valid_in_any_pack("hello"));
    let cands = m.fuzzy_vocab_candidates("helo", 2);
    assert!(cands.iter().any(|(w, _)| w == "hello"));
    assert!(
        !cands.iter().any(|(w, _)| w == "hellp"),
        "never a correction target"
    );
}

#[test]
fn quantization_round_trip_is_idempotent_so_repeated_updates_never_drift() {
    for q in 1u8..=226 {
        assert_eq!(
            quantize_freq(dequantize_freq(q)),
            q,
            "code {q} drifts on re-encode"
        );
    }
}
