//! `ac-dictpack`: Block-sharded compressed dictionary format (`ACPK1` v1 & v2) with
//! lazy on-demand decompression, CRC32 integrity verification, strict DoS bounds,
//! and byte-bounded LRU caching.

pub mod cache;
pub mod format;

pub use cache::{
    CacheStats, LazyDictPack, MultiPackManager, PackContents, DEFAULT_CACHE_BUDGET_BYTES,
    MIN_BUDGET_BYTES,
};
pub use format::{
    dequantize_freq, prefix_bucket, quantize_freq, read_pack_index, vocab_sub_bucket, write_pack,
    write_pack_with_flags, CompressionCodec, DecodedShard, PackError, PackMetadata, PackResult,
    ShardIndexEntry, ShardKey, ShardKind, ACPK_MAGIC, ACPK_VERSION, ACPK_VERSION_V1,
    ACPK_VERSION_V2, FLAG_PROTECT_ONLY, MAX_SHARD_COMPRESSED_BYTES, MAX_SHARD_UNCOMPRESSED_BYTES,
};

#[cfg(test)]
mod tests {
    use super::*;
    use ac_core::CorrectionRule;
    use tempfile::tempdir;

    /// v3 packs store frequencies on a 1-byte log scale: decoded values are within 5 % of the original.
    fn assert_freq_close(got: Option<u32>, want: u32) {
        let g = got.expect("word present") as f64;
        let w = want as f64;
        assert!((g - w).abs() / w <= 0.05, "freq {g} not within 5% of {w}");
    }

    #[test]
    fn pack_lazy_loads_only_requested_v2_subshards_and_evicts_under_budget() {
        let dir = tempdir().expect("tempdir");
        let pack_path = dir.path().join("en-US.acpack");

        let vocab = vec![
            ("the".to_string(), 100_000),
            ("ten".to_string(), 50_000),
            ("cat".to_string(), 40_000),
            ("hello".to_string(), 9_000),
            ("application".to_string(), 2_000),
            ("dictionary".to_string(), 1_700),
        ];
        let rules = vec![
            CorrectionRule::new("r1", "teh", "the"),
            CorrectionRule::new("r2", "recieve", "receive"),
        ];
        let bigrams = vec![("in".to_string(), "the".to_string(), 50_000)];
        let guards = vec!["main".to_string(), "bus".to_string()];

        let meta = PackMetadata {
            language_code: "en-US".into(),
            display_name: "English (US)".into(),
            pack_version: "2.0.0".into(),
            license: "MIT OR Apache-2.0".into(),
            sources: vec!["unit_test".into()],
            total_vocab_words: vocab.len(),
            total_rules: rules.len(),
            total_bigrams: bigrams.len(),
            total_homograph_guards: guards.len(),
        };

        write_pack(
            &pack_path,
            &meta,
            CompressionCodec::Zlib,
            &vocab,
            &rules,
            &bigrams,
            &guards,
        )
        .expect("write pack");

        let pack = LazyDictPack::open(&pack_path, 32 * 1024).expect("open pack");
        assert_eq!(pack.version(), ACPK_VERSION);
        // Immediately after open, ZERO shards are decompressed!
        assert_eq!(pack.stats().cached_shards, 0);

        // Query "the" -> decompresses ONLY (len=3, first='t') sub-shard (NOT len=3 first='c')
        assert_freq_close(pack.lookup_word_frequency("the").expect("lookup"), 100_000);
        assert_eq!(pack.stats().cached_shards, 1);
        assert_eq!(pack.stats().cache_misses, 1);

        // Query "ten" -> hits the same (len=3, first='t') sub-shard in cache!
        assert_freq_close(pack.lookup_word_frequency("ten").expect("lookup2"), 50_000);
        assert_eq!(pack.stats().cache_hits, 1);
        assert_eq!(pack.stats().cached_shards, 1);

        // Rule lookup loads ONLY prefix='t' shard
        let r = pack.lookup_rule("teh").expect("rule").expect("found");
        assert_eq!(r.replacement, "the");
        assert_eq!(pack.stats().cached_shards, 2);

        // Homograph guard uses O(log n) binary search on sorted guards
        assert!(pack.is_homograph_guard("bus").expect("hg"));
        assert!(!pack.is_homograph_guard("notaguard").expect("hg2"));

        // Explicit cache eviction releases RAM
        pack.evict_all();
        assert_eq!(pack.stats().cached_shards, 0);
        assert_eq!(pack.stats().cached_bytes, 0);
    }

    #[test]
    fn corrupt_shard_payload_fails_crc32_verification() {
        let dir = tempdir().expect("tempdir");
        let pack_path = dir.path().join("corrupt.acpack");

        let vocab = vec![("hello".to_string(), 9_000)];
        let meta = PackMetadata {
            language_code: "en-US".into(),
            display_name: "Test".into(),
            pack_version: "2.0.0".into(),
            license: "MIT".into(),
            sources: vec![],
            total_vocab_words: 1,
            total_rules: 0,
            total_bigrams: 0,
            total_homograph_guards: 0,
        };
        write_pack(
            &pack_path,
            &meta,
            CompressionCodec::Raw,
            &vocab,
            &[],
            &[],
            &[],
        )
        .expect("write");

        let mut bytes = std::fs::read(&pack_path).expect("read");
        if let Some(last) = bytes.last_mut() {
            *last ^= 0xFF;
        }
        std::fs::write(&pack_path, bytes).expect("corrupt write");

        let pack = LazyDictPack::open(&pack_path, 32 * 1024).expect("open");
        assert!(matches!(
            pack.lookup_word_frequency("hello"),
            Err(PackError::ChecksumMismatch { .. })
        ));
    }

    #[test]
    fn regression_forged_compressed_len_oom_rejected_at_index_open() {
        let dir = tempdir().expect("tempdir");
        let pack_path = dir.path().join("evil_oom.acpack");

        let vocab = vec![("hello".to_string(), 9_000)];
        let meta = PackMetadata {
            language_code: "evil".into(),
            display_name: "Evil".into(),
            pack_version: "2.0.0".into(),
            license: "MIT".into(),
            sources: vec![],
            total_vocab_words: 1,
            total_rules: 0,
            total_bigrams: 0,
            total_homograph_guards: 0,
        };
        write_pack(
            &pack_path,
            &meta,
            CompressionCodec::Zlib,
            &vocab,
            &[],
            &[],
            &[],
        )
        .expect("write");

        // Locate the shard directory row and forge compressed_len = u32::MAX (4 GiB OOM attempt)
        let mut bytes = std::fs::read(&pack_path).expect("read");
        let meta_len = u32::from_le_bytes([bytes[28], bytes[29], bytes[30], bytes[31]]) as usize;
        let row_start = 40 + meta_len;
        bytes[row_start + 12..row_start + 16].copy_from_slice(&u32::MAX.to_le_bytes());
        std::fs::write(&pack_path, &bytes).expect("write forged");

        let res = LazyDictPack::open(&pack_path, 32 * 1024);
        assert!(
            matches!(
                res,
                Err(PackError::ShardTooLarge(_)) | Err(PackError::InvalidHeader)
            ),
            "Forged compressed_len=u32::MAX must be rejected before allocation"
        );
    }

    #[test]
    fn regression_truncated_header_rejected_cleanly() {
        let dir = tempdir().expect("tempdir");
        let pack_path = dir.path().join("trunc.acpack");
        std::fs::write(&pack_path, b"ACPK1\0\0\0short").expect("write");
        assert!(matches!(
            LazyDictPack::open(&pack_path, 32 * 1024),
            Err(PackError::InvalidHeader)
        ));
    }

    #[test]
    fn concurrent_lookups_are_correct_and_respect_cache_budget() {
        use std::sync::Arc;
        let dir = tempdir().expect("tempdir");
        let pack_path = dir.path().join("conc.acpack");
        // Many words across many (len, first-letter) sub-shards.
        let mut vocab = Vec::new();
        for a in b'a'..=b'z' {
            for n in 0..40u32 {
                vocab.push((format!("{}word{:03}", a as char, n), 1000 + n));
            }
        }
        let meta = PackMetadata {
            language_code: "en-US".into(),
            display_name: "Concurrent".into(),
            pack_version: "2.0.0".into(),
            license: "MIT".into(),
            sources: vec![],
            total_vocab_words: vocab.len(),
            total_rules: 0,
            total_bigrams: 0,
            total_homograph_guards: 0,
        };
        write_pack(
            &pack_path,
            &meta,
            CompressionCodec::Zlib,
            &vocab,
            &[],
            &[],
            &[],
        )
        .expect("write");
        // Tiny budget forces constant eviction + re-loading under contention.
        let budget = 16 * 1024;
        let pack = Arc::new(LazyDictPack::open(&pack_path, budget).expect("open"));

        let mut handles = Vec::new();
        for t in 0..8u32 {
            let pack = Arc::clone(&pack);
            handles.push(std::thread::spawn(move || {
                for i in 0..400u32 {
                    let a = (b'a' + ((i + t * 3) % 26) as u8) as char;
                    let n = (i * 7 + t) % 40;
                    let w = format!("{}word{:03}", a, n);
                    assert_freq_close(pack.lookup_word_frequency(&w).expect("lookup"), 1000 + n);
                    assert_eq!(pack.lookup_word_frequency("zzzzzzzzz").expect("miss"), None);
                }
            }));
        }
        for h in handles {
            h.join().expect("thread panicked");
        }
        let st = pack.stats();
        assert!(
            st.cached_bytes <= budget,
            "budget violated: {}",
            st.cached_bytes
        );
    }
}
