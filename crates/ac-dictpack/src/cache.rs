//! On-demand lazy shard loader with strict byte-bounded LRU cache and eviction.
//!
//! Guarantees:
//! - Opening a `.acpack` file reads ONLY the 40-byte header, metadata, and tiny shard directory.
//! - Vocabulary and rule shards remain compressed on disk until a lookup hits their specific bucket.
//! - Decompressed shards are stored in a byte-bounded LRU cache (`max_cache_bytes`) that is NEVER exceeded.
//! - When the budget is exceeded, least-recently-used shards are evicted immediately.
//! - Independent language packs can be mounted, queried, and unloaded without touching other packs.

use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use ac_core::extensions::{ExternalDictProvider, PackValidity};
use ac_core::CorrectionRule;

use crate::format::{
    crc32_of, decode_shard, decompress_bytes, prefix_bucket, read_pack_index, vocab_sub_bucket,
    CompressionCodec, DecodedShard, PackError, PackMetadata, PackResult, ShardIndexEntry, ShardKey,
    ShardKind, ACPK_VERSION_V2, FLAG_PROTECT_ONLY,
};

pub const DEFAULT_CACHE_BUDGET_BYTES: usize = 4 * 1024 * 1024; // 4 MiB default cap per pack
/// Smallest cache a pack may be scaled down to (a few shards stay resident).
pub const MIN_BUDGET_BYTES: usize = 16 * 1024;

/// Fully decoded pack contents (see [`LazyDictPack::dump_all`]).
#[derive(Debug, Clone, Default)]
pub struct PackContents {
    pub metadata: PackMetadata,
    pub vocab: Vec<(String, u32)>,
    pub rules: Vec<CorrectionRule>,
    pub bigrams: Vec<(String, String, u32)>,
    pub homograph_guards: Vec<String>,
}

/// Runtime cache and lazy-loading telemetry (privacy-safe: counts & bytes only).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheStats {
    pub cache_hits: u64,
    pub cache_misses: u64,
    pub evictions: u64,
    pub cached_shards: usize,
    pub cached_bytes: usize,
    pub budget_bytes: usize,
    pub total_shards_in_pack: usize,
}

struct LruState {
    order: VecDeque<ShardKey>,
    entries: HashMap<ShardKey, (Arc<DecodedShard>, usize)>,
    cached_bytes: usize,
    hits: u64,
    misses: u64,
    evictions: u64,
}

/// Lazy, thread-safe reader for a single `.acpack` language pack.
pub struct LazyDictPack {
    path: PathBuf,
    version: u16,
    flags: u8,
    codec: CompressionCodec,
    metadata: PackMetadata,
    index: HashMap<ShardKey, ShardIndexEntry>,
    /// Runtime-adjustable cache cap (see `set_budget`).
    budget_bytes: AtomicUsize,
    /// Pack file handle. Held ONLY for the seek+read of one compressed shard so that
    /// cache hits and CPU-bound decompression/parsing never wait on disk I/O.
    io: Mutex<File>,
    state: Mutex<LruState>,
}

impl std::fmt::Debug for LazyDictPack {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LazyDictPack")
            .field("path", &self.path)
            .field("version", &self.version)
            .field("language_code", &self.metadata.language_code)
            .field("budget_bytes", &self.budget_bytes.load(Ordering::Relaxed))
            .finish()
    }
}

impl LazyDictPack {
    /// Opens an `.acpack` file, reading ONLY the header, metadata, and shard directory table.
    pub fn open(path: impl AsRef<Path>, budget_bytes: usize) -> PackResult<Self> {
        let path_buf = path.as_ref().to_path_buf();
        let mut file = File::open(&path_buf)?;
        let (version, codec, metadata, index) = read_pack_index(&mut file)?;
        // Header byte 11 holds the flags (already covered by the header CRC verified above).
        let flags = {
            let mut b = [0u8; 12];
            file.seek(SeekFrom::Start(0))?;
            file.read_exact(&mut b)?;
            b[11]
        };

        Ok(Self {
            path: path_buf,
            version,
            flags,
            codec,
            metadata,
            index,
            budget_bytes: AtomicUsize::new(budget_bytes.max(MIN_BUDGET_BYTES)),
            io: Mutex::new(file),
            state: Mutex::new(LruState {
                order: VecDeque::new(),
                entries: HashMap::new(),
                cached_bytes: 0,
                hits: 0,
                misses: 0,
                evictions: 0,
            }),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn version(&self) -> u16 {
        self.version
    }

    /// Protect-only packs (header flag) make their words valid but are never offered as correction targets.
    pub fn is_protect_only(&self) -> bool {
        self.flags & FLAG_PROTECT_ONLY != 0
    }

    pub fn metadata(&self) -> &PackMetadata {
        &self.metadata
    }

    pub fn stats(&self) -> CacheStats {
        let g = self.state.lock();
        CacheStats {
            cache_hits: g.hits,
            cache_misses: g.misses,
            evictions: g.evictions,
            cached_shards: g.entries.len(),
            cached_bytes: g.cached_bytes,
            budget_bytes: self.budget_bytes.load(Ordering::Relaxed),
            total_shards_in_pack: self.index.len(),
        }
    }

    /// Eviction preference under memory pressure: bigram data first (rarely needed), then
    /// vocabulary shards (least-recently-used first); typo rules and homograph guards are the
    /// small, high-value data ("most commonly misspelled words") and are evicted last.
    fn pick_victim(order: &VecDeque<ShardKey>) -> Option<usize> {
        for kind in [ShardKind::Bigrams, ShardKind::VocabByLen] {
            if let Some(pos) = order.iter().position(|k| k.kind == kind) {
                return Some(pos);
            }
        }
        if order.is_empty() {
            None
        } else {
            Some(0)
        }
    }

    /// Evicts until `cached_bytes <= limit`.
    fn evict_to_fit(g: &mut LruState, limit: usize) {
        while g.cached_bytes > limit {
            let Some(pos) = Self::pick_victim(&g.order) else {
                break;
            };
            let Some(victim) = g.order.remove(pos) else {
                break;
            };
            if let Some((_old, old_bytes)) = g.entries.remove(&victim) {
                g.cached_bytes = g.cached_bytes.saturating_sub(old_bytes);
                g.evictions += 1;
            }
        }
    }

    /// Changes the cache budget at runtime. Lowering it evicts immediately; the on-disk pack and
    /// everything else is untouched, so raising it again restores full speed (reversible).
    pub fn set_budget(&self, bytes: usize) {
        let b = bytes.max(MIN_BUDGET_BYTES);
        self.budget_bytes.store(b, Ordering::Relaxed);
        let mut g = self.state.lock();
        Self::evict_to_fit(&mut g, b);
    }

    /// Decodes the whole pack (every shard, CRC-verified) without disturbing the LRU cache
    /// accounting beyond normal loads. Used by the additive updater to merge packs. Memory is
    /// bounded by the pack size (tens of MB at most), and it is only called on explicit update.
    pub fn dump_all(&self) -> PackResult<PackContents> {
        let mut out = PackContents {
            metadata: self.metadata.clone(),
            ..PackContents::default()
        };
        let mut keys: Vec<ShardKey> = self.index.keys().copied().collect();
        keys.sort_by_key(|k| (k.kind as u8, k.bucket));
        for key in keys {
            let Some(shard) = self.get_or_load_shard(key)? else {
                continue;
            };
            match &*shard {
                DecodedShard::Vocab(v) => out.vocab.extend(v.iter().cloned()),
                DecodedShard::Rules(r) => out.rules.extend(r.iter().cloned()),
                DecodedShard::Bigrams(m) => {
                    for (w1, nexts) in m {
                        for (w2, f) in nexts {
                            out.bigrams.push((w1.clone(), w2.clone(), *f));
                        }
                    }
                }
                DecodedShard::HomographGuards(g) => out.homograph_guards.extend(g.iter().cloned()),
            }
        }
        Ok(out)
    }

    pub fn budget(&self) -> usize {
        self.budget_bytes.load(Ordering::Relaxed)
    }

    /// Sum of the uncompressed shard sizes (an upper-level estimate of the decoded footprint).
    pub fn total_uncompressed_bytes(&self, include_bigrams: bool) -> usize {
        self.index
            .iter()
            .filter(|(k, _)| include_bigrams || k.kind != ShardKind::Bigrams)
            .map(|(_, e)| e.uncompressed_len as usize)
            .sum()
    }

    /// Loads every shard into the cache ("keep the entire dictionary in RAM"). The caller must
    /// have raised the budget first; shards that do not fit are simply not cached.
    pub fn warm_all(&self, include_bigrams: bool) -> PackResult<usize> {
        let mut keys: Vec<ShardKey> = self.index.keys().copied().collect();
        keys.sort_by_key(|k| (k.kind as u8, k.bucket));
        for key in keys {
            if !include_bigrams && key.kind == ShardKind::Bigrams {
                continue;
            }
            self.get_or_load_shard(key)?;
        }
        Ok(self.state.lock().cached_bytes)
    }

    /// Immediately evicts all cached shards to release RAM while keeping the pack mounted.
    pub fn evict_all(&self) {
        let mut g = self.state.lock();
        g.evictions += g.entries.len() as u64;
        g.entries.clear();
        g.order.clear();
        g.cached_bytes = 0;
    }

    /// Looks up a word's frequency by lazily loading ONLY its exact shard (v2 sub-shard or v1 length shard).
    pub fn lookup_word_frequency(&self, word_lower: &str) -> PackResult<Option<u32>> {
        let bucket = if self.version >= ACPK_VERSION_V2 {
            vocab_sub_bucket(word_lower)
        } else {
            (word_lower.chars().count().min(16)) as u16
        };
        let key = ShardKey {
            kind: ShardKind::VocabByLen,
            bucket,
        };
        let Some(shard) = self.get_or_load_shard(key)? else {
            return Ok(None);
        };
        if let DecodedShard::Vocab(entries) = shard.as_ref() {
            if let Ok(pos) = entries.binary_search_by(|(w, _)| w.as_str().cmp(word_lower)) {
                return Ok(Some(entries[pos].1));
            }
        }
        Ok(None)
    }

    /// How often `next_lower` follows `prev_lower` in this pack's bigram list, if listed.
    pub fn lookup_bigram_frequency(
        &self,
        prev_lower: &str,
        next_lower: &str,
    ) -> PackResult<Option<u32>> {
        let key = ShardKey {
            kind: ShardKind::Bigrams,
            bucket: 0,
        };
        let Some(shard) = self.get_or_load_shard(key)? else {
            return Ok(None);
        };
        if let DecodedShard::Bigrams(map) = shard.as_ref() {
            if let Some(nexts) = map.get(prev_lower) {
                return Ok(nexts.iter().find(|(w, _)| w == next_lower).map(|(_, f)| *f));
            }
        }
        Ok(None)
    }

    /// Returns vocabulary shards within `[len - max_dist ..= len + max_dist]`.
    /// On v2 sub-sharded packs, optionally filters by `first_char_hint` for sub-millisecond cold loads.
    pub fn vocab_shards_for_fuzzy(
        &self,
        char_len: usize,
        max_dist: usize,
        first_char_hint: Option<char>,
    ) -> PackResult<Vec<Arc<DecodedShard>>> {
        let min_l = char_len.saturating_sub(max_dist).min(16) as u16;
        let max_l = char_len.saturating_add(max_dist).min(16) as u16;
        let mut out = Vec::new();

        if self.version >= ACPK_VERSION_V2 {
            let letter_filter: Option<u16> = first_char_hint.map(|c| {
                if c.is_ascii_alphabetic() {
                    (c.to_ascii_lowercase() as u8 - b'a') as u16
                } else {
                    26
                }
            });
            for l in min_l..=max_l {
                if let Some(idx) = letter_filter {
                    let key = ShardKey {
                        kind: ShardKind::VocabByLen,
                        bucket: (l << 5) | idx,
                    };
                    if let Some(shard) = self.get_or_load_shard(key)? {
                        out.push(shard);
                    }
                } else {
                    for idx in 0..=26u16 {
                        let key = ShardKey {
                            kind: ShardKind::VocabByLen,
                            bucket: (l << 5) | idx,
                        };
                        if let Some(shard) = self.get_or_load_shard(key)? {
                            out.push(shard);
                        }
                    }
                }
            }
        } else {
            for b in min_l..=max_l {
                let key = ShardKey {
                    kind: ShardKind::VocabByLen,
                    bucket: b,
                };
                if let Some(shard) = self.get_or_load_shard(key)? {
                    out.push(shard);
                }
            }
        }
        Ok(out)
    }

    /// Looks up an explicit correction rule by lazily loading ONLY its prefix shard.
    pub fn lookup_rule(&self, word_lower: &str) -> PackResult<Option<CorrectionRule>> {
        let key = ShardKey {
            kind: ShardKind::RulesByPrefix,
            bucket: prefix_bucket(word_lower),
        };
        let Some(shard) = self.get_or_load_shard(key)? else {
            return Ok(None);
        };
        if let DecodedShard::Rules(rules) = shard.as_ref() {
            for r in rules {
                if r.enabled && r.source.to_lowercase() == word_lower {
                    return Ok(Some(r.clone()));
                }
            }
        }
        Ok(None)
    }

    /// Checks whether a word is a cross-lingual homograph guard (e.g., valid in both
    /// English and Hinglish like `bus`, `main`, `hum`, `log`, `par`, `mat`).
    pub fn is_homograph_guard(&self, word_lower: &str) -> PackResult<bool> {
        let key = ShardKey {
            kind: ShardKind::HomographGuards,
            bucket: 0,
        };
        let Some(shard) = self.get_or_load_shard(key)? else {
            return Ok(false);
        };
        if let DecodedShard::HomographGuards(guards) = shard.as_ref() {
            if self.version >= ACPK_VERSION_V2 {
                return Ok(guards
                    .binary_search_by(|g| g.as_str().cmp(word_lower))
                    .is_ok());
            }
            return Ok(guards.iter().any(|g| g.eq_ignore_ascii_case(word_lower)));
        }
        Ok(false)
    }

    fn get_or_load_shard(&self, key: ShardKey) -> PackResult<Option<Arc<DecodedShard>>> {
        let Some(entry) = self.index.get(&key).copied() else {
            return Ok(None);
        };

        // 1. Fast path: hit under the (short) LRU lock only.
        {
            let mut g = self.state.lock();
            if let Some((shard, _bytes)) = g.entries.get(&key).cloned() {
                g.hits += 1;
                if let Some(pos) = g.order.iter().position(|k| *k == key) {
                    g.order.remove(pos);
                }
                g.order.push_back(key);
                return Ok(Some(shard));
            }
        }

        // 2. Miss: read ONLY this shard's compressed bytes (bounds pre-validated in
        //    read_pack_index). The LRU lock is NOT held; only the file handle is.
        let mut comp = vec![0u8; entry.compressed_len as usize];
        {
            let mut f = self.io.lock();
            f.seek(SeekFrom::Start(entry.offset))?;
            f.read_exact(&mut comp)?;
        }

        // 3. Decompress, verify and parse with no lock held.
        let uncomp = decompress_bytes(&comp, self.codec, entry.uncompressed_len as usize, true)?;
        let actual_crc = crc32_of(&uncomp);
        if actual_crc != entry.crc32 {
            return Err(PackError::ChecksumMismatch {
                expected: entry.crc32,
                actual: actual_crc,
            });
        }

        let decoded = decode_shard(key.kind, self.version, &uncomp)?;

        let est_bytes = decoded.estimated_bytes();
        let arc_shard = Arc::new(decoded);

        // 4. Insert under the LRU lock. Another thread may have loaded the same shard
        //    while we were decoding; if so, reuse its entry so accounting stays exact.
        let mut g = self.state.lock();
        g.misses += 1;
        if let Some((existing, _)) = g.entries.get(&key).cloned() {
            return Ok(Some(existing));
        }

        // Strictly enforce budget: if a single shard alone exceeds budget_bytes, return it
        // without caching so `cached_bytes <= budget_bytes` is never violated.
        let budget = self.budget_bytes.load(Ordering::Relaxed);
        if est_bytes <= budget {
            Self::evict_to_fit(&mut g, budget.saturating_sub(est_bytes));
            g.cached_bytes += est_bytes;
            g.order.push_back(key);
            g.entries.insert(key, (Arc::clone(&arc_shard), est_bytes));
        }

        Ok(Some(arc_shard))
    }
}

/// Manages multiple independent language packs (e.g. `en-US` + `hi-Latn`)
/// that can be mounted, queried, and unloaded independently at runtime.
#[derive(Default)]
pub struct MultiPackManager {
    packs: parking_lot::RwLock<HashMap<String, Arc<LazyDictPack>>>,
}

impl std::fmt::Debug for MultiPackManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MultiPackManager")
            .field("loaded_languages", &self.loaded_languages())
            .finish()
    }
}

impl MultiPackManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn mount(&self, path: impl AsRef<Path>, budget_bytes: usize) -> PackResult<PackMetadata> {
        let pack = Arc::new(LazyDictPack::open(path, budget_bytes)?);
        let meta = pack.metadata().clone();
        self.packs.write().insert(meta.language_code.clone(), pack);
        Ok(meta)
    }

    pub fn unload(&self, language_code: &str) -> bool {
        self.packs.write().remove(language_code).is_some()
    }

    /// Mounted packs with their role: `(metadata, protect_only)`, sorted by language code.
    /// Protect-only packs are auxiliary resources (they protect valid words but are never a
    /// correction source) and must not be presented as user-selectable languages.
    pub fn all_pack_info(&self) -> Vec<(PackMetadata, bool)> {
        let mut v: Vec<(PackMetadata, bool)> = self
            .packs
            .read()
            .values()
            .map(|p| (p.metadata().clone(), p.is_protect_only()))
            .collect();
        v.sort_by(|a, b| a.0.language_code.cmp(&b.0.language_code));
        v
    }

    /// Metadata of every mounted pack, sorted by language code.
    pub fn all_metadata(&self) -> Vec<PackMetadata> {
        let mut v: Vec<PackMetadata> = self
            .packs
            .read()
            .values()
            .map(|p| p.metadata().clone())
            .collect();
        v.sort_by(|a, b| a.language_code.cmp(&b.language_code));
        v
    }

    pub fn loaded_languages(&self) -> Vec<String> {
        let mut langs: Vec<String> = self.packs.read().keys().cloned().collect();
        langs.sort();
        langs
    }

    /// Sets every mounted pack's cache budget (runtime, reversible).
    pub fn set_budget_all(&self, bytes_per_pack: usize) {
        for pack in self.packs.read().values() {
            pack.set_budget(bytes_per_pack);
        }
    }

    /// Sum of the uncompressed sizes of all mounted packs (excluding bigrams unless asked).
    pub fn total_uncompressed_bytes(&self, include_bigrams: bool) -> usize {
        self.packs
            .read()
            .values()
            .map(|p| p.total_uncompressed_bytes(include_bigrams))
            .sum()
    }

    /// Loads every mounted pack fully into RAM; returns the total cached bytes.
    pub fn warm_all(&self, include_bigrams: bool) -> PackResult<usize> {
        let mut total = 0;
        for pack in self.packs.read().values() {
            total += pack.warm_all(include_bigrams)?;
        }
        Ok(total)
    }

    /// Aggregate cache statistics across all mounted packs.
    pub fn total_cached_bytes(&self) -> usize {
        self.packs
            .read()
            .values()
            .map(|p| p.stats().cached_bytes)
            .sum()
    }

    pub fn evict_all_caches(&self) {
        for pack in self.packs.read().values() {
            pack.evict_all();
        }
    }

    pub fn is_valid_in_any_pack(&self, word_lower: &str) -> bool {
        for pack in self.packs.read().values() {
            if matches!(pack.lookup_word_frequency(word_lower), Ok(Some(_))) {
                return true;
            }
        }
        false
    }

    pub fn is_homograph_guarded(&self, word_lower: &str) -> bool {
        for pack in self.packs.read().values() {
            if matches!(pack.is_homograph_guard(word_lower), Ok(true)) {
                return true;
            }
        }
        false
    }

    pub fn lookup_rule_in_packs(&self, word_lower: &str) -> Option<(String, CorrectionRule)> {
        let guard = self.packs.read();
        // Deterministic language order so multi-pack rule lookup never depends on HashMap seed
        let mut langs: Vec<&String> = guard.keys().collect();
        langs.sort();
        for lang in langs {
            if let Some(pack) = guard.get(lang) {
                if let Ok(Some(rule)) = pack.lookup_rule(word_lower) {
                    return Some((lang.clone(), rule));
                }
            }
        }
        None
    }

    pub fn all_stats(&self) -> HashMap<String, CacheStats> {
        self.packs
            .read()
            .iter()
            .map(|(k, p)| (k.clone(), p.stats()))
            .collect()
    }
}

impl ExternalDictProvider for MultiPackManager {
    fn is_valid_word(&self, word_lower: &str) -> bool {
        self.is_valid_in_any_pack(word_lower)
    }

    fn is_homograph_guarded(&self, word_lower: &str) -> bool {
        MultiPackManager::is_homograph_guarded(self, word_lower)
    }

    fn validity(&self, word_lower: &str) -> PackValidity {
        // Romanised Hindi lists are huge and corpus-derived, so their rare entries include typing
        // noise. A spelling found only there is "weak"; a word of English (protect-only tech
        // terms included) or of any other mounted language, or a declared homograph, is "strong".
        let guard = self.packs.read();
        let mut weak_freq: Option<u32> = None;
        let mut in_core = false;
        let mut english_collision = false;
        for (code, pack) in guard.iter() {
            let Ok(Some(freq)) = pack.lookup_word_frequency(word_lower) else {
                continue;
            };
            if !code.starts_with("hi-Latn") {
                return PackValidity::Strong;
            }
            in_core |= !pack.is_protect_only();
            english_collision |= code.as_str() == "hi-Latn-ambig";
            weak_freq = Some(weak_freq.map_or(freq, |f| f.max(freq)));
        }
        drop(guard);
        match weak_freq {
            Some(_) if self.is_homograph_guarded(word_lower) => PackValidity::Strong,
            Some(frequency) => PackValidity::Weak {
                frequency,
                noisy: !in_core,
                english_collision,
            },
            None => PackValidity::NotFound,
        }
    }

    fn english_frequency(&self, word_lower: &str) -> Option<u32> {
        let guard = self.packs.read();
        guard
            .iter()
            .filter(|(code, _)| code.starts_with("en"))
            .filter_map(|(_, p)| p.lookup_word_frequency(word_lower).ok().flatten())
            .max()
    }

    fn english_bigram_frequency(&self, prev_lower: &str, next_lower: &str) -> Option<u32> {
        let guard = self.packs.read();
        guard
            .iter()
            .filter(|(code, _)| code.starts_with("en"))
            .filter_map(|(_, p)| {
                p.lookup_bigram_frequency(prev_lower, next_lower)
                    .ok()
                    .flatten()
            })
            .max()
    }

    fn lookup_rule(&self, word_lower: &str) -> Option<CorrectionRule> {
        self.lookup_rule_in_packs(word_lower).map(|(_, rule)| rule)
    }

    fn fuzzy_vocab_candidates(&self, typed_lower: &str, max_dist: usize) -> Vec<(String, u32)> {
        self.vocab_candidates_where(typed_lower, max_dist, |_| true)
    }

    fn romanised_vocab_candidates(&self, typed_lower: &str, max_dist: usize) -> Vec<(String, u32)> {
        self.vocab_candidates_where(typed_lower, max_dist, |code| code.starts_with("hi-Latn"))
    }
}

impl MultiPackManager {
    /// Vocabulary near `typed_lower` from the correctable packs whose language code passes
    /// `include`.
    fn vocab_candidates_where(
        &self,
        typed_lower: &str,
        max_dist: usize,
        include: impl Fn(&str) -> bool,
    ) -> Vec<(String, u32)> {
        /// Hard cap so a huge pack can never make one keystroke decision unbounded.
        const MAX_EXTRA_FUZZY_CANDIDATES: usize = 50_000;
        let len = typed_lower.chars().count();
        // Typos rarely change the first letter; the hint limits cold loads to a few sub-shards.
        let first = typed_lower.chars().next();
        // The first two letters swapped (`fofice` -> office) is a common slip too, so the
        // sub-shards of the second letter are read as well.
        let second = typed_lower.chars().nth(1).filter(|c| Some(*c) != first);
        let guard = self.packs.read();
        let mut langs: Vec<&String> = guard.keys().collect();
        langs.sort();
        let mut out: Vec<(String, u32)> = Vec::new();
        for lang in langs {
            // Protect-only romanised-Hindi packs (the extended and ambiguous tiers, full of noise)
            // never supply correction targets. English protect-only packs (tech and internet
            // terms) do: a slip of `kubernetes` should become `kubernetes`, not a dictionary word.
            if (guard[lang].is_protect_only() && !lang.starts_with("en")) || !include(lang) {
                continue;
            }
            let Ok(shards) = guard[lang].vocab_shards_for_fuzzy(len, max_dist, first) else {
                continue;
            };
            for shard in shards {
                if let DecodedShard::Vocab(words) = &*shard {
                    let room = MAX_EXTRA_FUZZY_CANDIDATES.saturating_sub(out.len());
                    // Frequency 0 marks a protect-only word (rare US spellings and inflections
                    // from SCOWL): it is valid, so never changed, but never offered as a fix.
                    out.extend(words.iter().filter(|(_, f)| *f > 0).take(room).cloned());
                }
            }
            // From the second letter's shards only words that start with the two letters swapped
            // (and have the same length) are taken, so the candidate list stays as small as before.
            let (Some(a), Some(b)) = (first, second) else {
                continue;
            };
            let Ok(more) = guard[lang].vocab_shards_for_fuzzy(len, 0, second) else {
                continue;
            };
            for shard in more {
                if let DecodedShard::Vocab(words) = &*shard {
                    out.extend(
                        words
                            .iter()
                            .filter(|(w, _)| {
                                let mut c = w.chars();
                                c.next() == Some(b) && c.next() == Some(a)
                            })
                            .take(MAX_EXTRA_FUZZY_CANDIDATES.saturating_sub(out.len()))
                            .cloned()
                            .collect::<Vec<_>>(),
                    );
                }
            }
        }
        out
    }
}
