//! Binary container format (`ACPK1`, format versions 1, 2 & 3) for independent,
//! block-sharded compressed language packs.
//!
//! Layout on disk (little-endian):
//! - Header (40 bytes):
//!   - `[0..8]`   Magic: `b"ACPK1\0\0\0"`
//!   - `[8..10]`  Format version: `u16` (`1` = length-only vocab shards, `2` = `(len, first_letter)` sub-sharded vocab, `3` = v2 sharding + compact binary vocab/bigram payloads)
//!   - `[10]`     Compression codec: `0 = Raw`, `1 = Zlib/Deflate (RFC 1950/1951)`
//!   - `[11]`     Flags: `u8` (bit 0 = `FLAG_PROTECT_ONLY`: the pack's words are valid/protected but are never offered as correction targets; other bits reserved = 0)
//!   - `[12..28]` Language tag (UTF-8, NUL-padded, e.g. `"en-US"`, `"hi-Latn"`)
//!   - `[28..32]` Metadata JSON compressed byte length (`u32`)
//!   - `[32..36]` Shard table entry count (`u32`)
//!   - `[36..40]` Header CRC32 (`u32` over bytes `[0..36]`)
//! - Metadata block (compressed JSON: license, provenance, version, counts)
//! - Shard directory table (`shard_count` * 28 bytes):
//!   - `kind: u8` (`1 = VocabByLen`, `2 = RulesByPrefix`, `3 = Bigrams`, `4 = HomographGuards`)
//!   - `bucket: u16` (v1: char length; v2: `(len_clamped << 5) | first_letter_idx` for Vocab, ASCII byte for Rules, 0 otherwise)
//!   - `reserved: u8`
//!   - `offset: u64` (absolute byte offset in `.acpack` file)
//!   - `compressed_len: u32`
//!   - `uncompressed_len: u32`
//!   - `entry_count: u32`
//!   - `crc32: u32` (CRC32 of uncompressed payload for corruption detection)
//! - Shard payload blocks (independently compressed; only requested shards are ever read/decompressed)

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use crc32fast::Hasher as Crc32;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use ac_core::CorrectionRule;

pub const ACPK_MAGIC: &[u8; 8] = b"ACPK1\0\0\0";
pub const ACPK_VERSION_V1: u16 = 1;
pub const ACPK_VERSION_V2: u16 = 2;
/// Current write version: v2 sharding + front-coded binary vocab and bigram payloads (1-byte log frequencies).
pub const ACPK_VERSION: u16 = 3;
/// Header flag bit 0: protect-only pack (valid-word protection, never a correction target).
pub const FLAG_PROTECT_ONLY: u8 = 1;
const MAX_WORD_BYTES: usize = 255;
const MAX_BIGRAM_STR_BYTES: usize = 1024;
pub const HEADER_LEN: usize = 40;
pub const SHARD_ENTRY_LEN: usize = 28;
pub const MAX_SHARD_COMPRESSED_BYTES: usize = 4 * 1024 * 1024; // 4 MiB per-shard compressed cap
pub const MAX_SHARD_UNCOMPRESSED_BYTES: usize = 4 * 1024 * 1024; // 4 MiB per-shard uncompressed cap
const MAX_PREALLOC_HINT_BYTES: usize = 64 * 1024; // Cap initial Vec::with_capacity hint

#[derive(Debug, Error)]
pub enum PackError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Invalid ACPK1 header or directory table")]
    InvalidHeader,
    #[error("Unsupported ACPK format version {0}")]
    UnsupportedVersion(u16),
    #[error("Unsupported compression codec {0}")]
    UnsupportedCodec(u8),
    #[error("CRC32 checksum mismatch on shard (expected {expected:#010x}, actual {actual:#010x})")]
    ChecksumMismatch { expected: u32, actual: u32 },
    #[error("Shard size {0} exceeds safety limit")]
    ShardTooLarge(usize),
    #[error("Shard length mismatch (expected {expected}, actual {actual})")]
    LengthMismatch { expected: usize, actual: usize },
    #[error("Malformed shard payload")]
    MalformedShard,
    #[error("JSON parse/serialize error: {0}")]
    Json(#[from] serde_json::Error),
}

pub type PackResult<T> = Result<T, PackError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum CompressionCodec {
    Raw = 0,
    Zlib = 1,
}

impl TryFrom<u8> for CompressionCodec {
    type Error = PackError;
    fn try_from(v: u8) -> Result<Self, Self::Error> {
        match v {
            0 => Ok(Self::Raw),
            1 => Ok(Self::Zlib),
            other => Err(PackError::UnsupportedCodec(other)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ShardKind {
    VocabByLen = 1,
    RulesByPrefix = 2,
    Bigrams = 3,
    HomographGuards = 4,
}

impl TryFrom<u8> for ShardKind {
    type Error = PackError;
    fn try_from(v: u8) -> Result<Self, Self::Error> {
        match v {
            1 => Ok(Self::VocabByLen),
            2 => Ok(Self::RulesByPrefix),
            3 => Ok(Self::Bigrams),
            4 => Ok(Self::HomographGuards),
            _ => Err(PackError::InvalidHeader),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ShardKey {
    pub kind: ShardKind,
    pub bucket: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShardIndexEntry {
    pub key: ShardKey,
    pub offset: u64,
    pub compressed_len: u32,
    pub uncompressed_len: u32,
    pub entry_count: u32,
    pub crc32: u32,
}

/// Provenance and licensing metadata embedded in every `.acpack` file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackMetadata {
    pub language_code: String,
    pub display_name: String,
    pub pack_version: String,
    pub license: String,
    pub sources: Vec<String>,
    pub total_vocab_words: usize,
    pub total_rules: usize,
    pub total_bigrams: usize,
    pub total_homograph_guards: usize,
}

/// Decoded payload stored in the bounded LRU cache.
#[derive(Debug, Clone)]
pub enum DecodedShard {
    Vocab(Vec<(String, u32)>),
    Rules(Vec<CorrectionRule>),
    Bigrams(HashMap<String, Vec<(String, u32)>>),
    HomographGuards(Vec<String>),
}

impl DecodedShard {
    /// Conservative heap memory estimate in bytes for LRU cache budget enforcement.
    pub fn estimated_bytes(&self) -> usize {
        match self {
            Self::Vocab(v) => v.iter().map(|(w, _)| w.len() + 32).sum::<usize>() + 64,
            Self::Rules(r) => {
                r.iter()
                    .map(|rule| rule.id.len() + rule.source.len() + rule.replacement.len() + 96)
                    .sum::<usize>()
                    + 64
            }
            Self::Bigrams(m) => {
                m.iter()
                    .map(|(k, v)| k.len() + 48 + v.iter().map(|(w, _)| w.len() + 32).sum::<usize>())
                    .sum::<usize>()
                    + 64
            }
            Self::HomographGuards(g) => g.iter().map(|w| w.len() + 24).sum::<usize>() + 64,
        }
    }
}

/// Computes the v2 `(len_clamped << 5) | first_letter_idx` sub-shard bucket for a lowercase word.
/// Splits large length buckets (~10k words) into ~26 tiny shards (~1–4 KiB each) for <500us cold loads.
pub fn vocab_sub_bucket(word_lower: &str) -> u16 {
    let len_bucket = (word_lower.chars().count().min(16)) as u16;
    let first_idx: u16 = match word_lower.chars().next() {
        Some(c) if c.is_ascii_alphabetic() => (c.to_ascii_lowercase() as u8 - b'a') as u16,
        _ => 26,
    };
    (len_bucket << 5) | first_idx
}

// ---------------------------------------------------------------------------------------------
// v3 compact payloads
// ---------------------------------------------------------------------------------------------

/// Quantizes a frequency to one byte: `0` = zero, `1..=16` stored exactly, above that a log scale
/// `16 + floor(log2(f / 16) * 7.5 + 0.5)` (max 226 for `u32::MAX`). Step ratio 2^(1/7.5) = 1.097, so decoded values are within
/// about 5 % of the original; the engine only ever uses log-normalised relative frequency. Re-encoding a decoded value returns the
/// same code, so repeated dictionary updates never drift. A vocabulary frequency of `0` marks a
/// protect-only word: valid (never changed) but never offered as a correction target.
pub fn quantize_freq(f: u32) -> u8 {
    if f == 0 {
        return 0;
    }
    if f <= 16 {
        return f as u8;
    }
    (16.0 + ((f as f64 / 16.0).log2() * 7.5 + 0.5).floor()).clamp(17.0, 255.0) as u8
}

/// Inverse of [`quantize_freq`]; never returns 0 for a non-zero code.
pub fn dequantize_freq(q: u8) -> u32 {
    if q <= 16 {
        return q as u32;
    }
    (16.0 * 2f64.powf((q as f64 - 16.0) / 7.5))
        .round()
        .clamp(1.0, u32::MAX as f64) as u32
}

fn put_varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push((v as u8 & 0x7F) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

struct Reader<'a> {
    b: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(b: &'a [u8]) -> Self {
        Self { b, pos: 0 }
    }
    fn remaining(&self) -> usize {
        self.b.len() - self.pos
    }
    fn u8(&mut self) -> PackResult<u8> {
        let v = *self.b.get(self.pos).ok_or(PackError::MalformedShard)?;
        self.pos += 1;
        Ok(v)
    }
    fn varint(&mut self) -> PackResult<u64> {
        let mut v: u64 = 0;
        for shift in (0..70).step_by(7) {
            let byte = self.u8()?;
            v |= ((byte & 0x7F) as u64) << shift;
            if byte & 0x80 == 0 {
                return Ok(v);
            }
        }
        Err(PackError::MalformedShard)
    }
    fn bytes(&mut self, n: usize) -> PackResult<&'a [u8]> {
        if n > self.remaining() {
            return Err(PackError::MalformedShard);
        }
        let s = &self.b[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }
}

/// Front-coded vocabulary shard: `varint count`, then per word (sorted ascending by bytes):
/// `u8 shared_prefix_len, u8 suffix_len, suffix bytes, u8 quantized_freq`.
pub(crate) fn encode_vocab_v3(entries: &[(String, u32)]) -> PackResult<Vec<u8>> {
    let mut out = Vec::with_capacity(entries.len() * 8 + 8);
    put_varint(&mut out, entries.len() as u64);
    let mut prev: &str = "";
    for (w, f) in entries {
        let mut p = w
            .bytes()
            .zip(prev.bytes())
            .take_while(|(a, b)| a == b)
            .count()
            .min(MAX_WORD_BYTES);
        while !w.is_char_boundary(p) {
            p -= 1;
        }
        let suffix = &w.as_bytes()[p..];
        if suffix.len() > MAX_WORD_BYTES {
            return Err(PackError::ShardTooLarge(w.len()));
        }
        out.push(p as u8);
        out.push(suffix.len() as u8);
        out.extend_from_slice(suffix);
        out.push(quantize_freq(*f));
        prev = w;
    }
    Ok(out)
}

pub(crate) fn decode_vocab_v3(data: &[u8]) -> PackResult<Vec<(String, u32)>> {
    let mut r = Reader::new(data);
    let count = r.varint()? as usize;
    if count > r.remaining() / 3 {
        return Err(PackError::MalformedShard);
    }
    let mut out: Vec<(String, u32)> = Vec::with_capacity(count);
    let mut prev: Vec<u8> = Vec::new();
    for _ in 0..count {
        let p = r.u8()? as usize;
        let sl = r.u8()? as usize;
        if p > prev.len() {
            return Err(PackError::MalformedShard);
        }
        let suffix = r.bytes(sl)?;
        let q = r.u8()?;
        let mut w = Vec::with_capacity(p + sl);
        w.extend_from_slice(&prev[..p]);
        w.extend_from_slice(suffix);
        if let Some((last, _)) = out.last() {
            if w.as_slice() <= last.as_bytes() {
                return Err(PackError::MalformedShard); // must be strictly ascending (binary search relies on it)
            }
        }
        prev = w.clone();
        let word = String::from_utf8(w).map_err(|_| PackError::MalformedShard)?;
        out.push((word, dequantize_freq(q)));
    }
    if r.remaining() != 0 {
        return Err(PackError::MalformedShard);
    }
    Ok(out)
}

/// Bigram shard: `varint groups`, per group `varint len1, w1, varint k`, then k x `varint len2, w2, u8 quantized_freq`.
/// Groups are sorted by `w1` so output is deterministic.
pub(crate) fn encode_bigrams_v3(map: &HashMap<String, Vec<(String, u32)>>) -> PackResult<Vec<u8>> {
    let mut keys: Vec<&String> = map.keys().collect();
    keys.sort();
    let mut out = Vec::new();
    put_varint(&mut out, keys.len() as u64);
    for k in keys {
        let v = &map[k];
        if k.len() > MAX_BIGRAM_STR_BYTES {
            return Err(PackError::ShardTooLarge(k.len()));
        }
        put_varint(&mut out, k.len() as u64);
        out.extend_from_slice(k.as_bytes());
        put_varint(&mut out, v.len() as u64);
        for (w2, f) in v {
            if w2.len() > MAX_BIGRAM_STR_BYTES {
                return Err(PackError::ShardTooLarge(w2.len()));
            }
            put_varint(&mut out, w2.len() as u64);
            out.extend_from_slice(w2.as_bytes());
            out.push(quantize_freq(*f));
        }
    }
    Ok(out)
}

pub(crate) fn decode_bigrams_v3(data: &[u8]) -> PackResult<HashMap<String, Vec<(String, u32)>>> {
    let mut r = Reader::new(data);
    let groups = r.varint()? as usize;
    if groups > r.remaining() / 3 {
        return Err(PackError::MalformedShard);
    }
    let mut map = HashMap::with_capacity(groups);
    for _ in 0..groups {
        let l1 = r.varint()? as usize;
        if l1 > MAX_BIGRAM_STR_BYTES {
            return Err(PackError::MalformedShard);
        }
        let w1 = String::from_utf8(r.bytes(l1)?.to_vec()).map_err(|_| PackError::MalformedShard)?;
        let k = r.varint()? as usize;
        if k > r.remaining() / 2 {
            return Err(PackError::MalformedShard);
        }
        let mut v = Vec::with_capacity(k);
        for _ in 0..k {
            let l2 = r.varint()? as usize;
            if l2 > MAX_BIGRAM_STR_BYTES {
                return Err(PackError::MalformedShard);
            }
            let w2 =
                String::from_utf8(r.bytes(l2)?.to_vec()).map_err(|_| PackError::MalformedShard)?;
            v.push((w2, dequantize_freq(r.u8()?)));
        }
        map.insert(w1, v);
    }
    if r.remaining() != 0 {
        return Err(PackError::MalformedShard);
    }
    Ok(map)
}

/// Decodes one decompressed shard payload according to the pack's format version.
pub(crate) fn decode_shard(kind: ShardKind, version: u16, data: &[u8]) -> PackResult<DecodedShard> {
    Ok(match kind {
        ShardKind::VocabByLen if version >= ACPK_VERSION => {
            DecodedShard::Vocab(decode_vocab_v3(data)?)
        }
        ShardKind::VocabByLen => DecodedShard::Vocab(serde_json::from_slice(data)?),
        ShardKind::RulesByPrefix => DecodedShard::Rules(serde_json::from_slice(data)?),
        ShardKind::Bigrams if version >= ACPK_VERSION => {
            DecodedShard::Bigrams(decode_bigrams_v3(data)?)
        }
        ShardKind::Bigrams => DecodedShard::Bigrams(serde_json::from_slice(data)?),
        ShardKind::HomographGuards => DecodedShard::HomographGuards(serde_json::from_slice(data)?),
    })
}

/// Writes an `ACPK1` (v2 sub-sharded) compressed language pack from raw vocabulary, rules, bigrams, and guards.
pub fn write_pack(
    path: &Path,
    metadata: &PackMetadata,
    codec: CompressionCodec,
    vocab: &[(String, u32)],
    rules: &[CorrectionRule],
    bigrams: &[(String, String, u32)],
    homograph_guards: &[String],
) -> PackResult<()> {
    write_pack_with_flags(
        path,
        metadata,
        codec,
        vocab,
        rules,
        bigrams,
        homograph_guards,
        0,
    )
}

/// Like [`write_pack`] with explicit header flags (see [`FLAG_PROTECT_ONLY`]).
#[allow(clippy::too_many_arguments)]
pub fn write_pack_with_flags(
    path: &Path,
    metadata: &PackMetadata,
    codec: CompressionCodec,
    vocab: &[(String, u32)],
    rules: &[CorrectionRule],
    bigrams: &[(String, String, u32)],
    homograph_guards: &[String],
    flags: u8,
) -> PackResult<()> {
    // 1. Partition vocabulary by v2 `(length_clamped, first_letter)` sub-bucket
    let mut vocab_buckets: HashMap<u16, Vec<(String, u32)>> = HashMap::new();
    for (w, freq) in vocab {
        let wl = w.trim().to_lowercase();
        if wl.is_empty() {
            continue;
        }
        let sub_bucket = vocab_sub_bucket(&wl);
        vocab_buckets
            .entry(sub_bucket)
            .or_default()
            .push((wl, *freq));
    }

    // 2. Partition explicit rules by lowercase first ASCII byte (or b'_' for non-ASCII)
    let mut rule_buckets: HashMap<u16, Vec<CorrectionRule>> = HashMap::new();
    for r in rules {
        let b = prefix_bucket(&r.source);
        rule_buckets.entry(b).or_default().push(r.clone());
    }

    // 3. Build shard payloads in deterministic key order
    let mut raw_shards: Vec<(ShardKey, u32, Vec<u8>)> = Vec::new();

    let mut vkeys: Vec<u16> = vocab_buckets.keys().copied().collect();
    vkeys.sort_unstable();
    for b in vkeys {
        if let Some(mut entries) = vocab_buckets.remove(&b) {
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            entries.dedup_by(|a, b| a.0 == b.0);
            let count = entries.len() as u32;
            let bytes = encode_vocab_v3(&entries)?;
            raw_shards.push((
                ShardKey {
                    kind: ShardKind::VocabByLen,
                    bucket: b,
                },
                count,
                bytes,
            ));
        }
    }

    let mut rkeys: Vec<u16> = rule_buckets.keys().copied().collect();
    rkeys.sort_unstable();
    for b in rkeys {
        if let Some(entries) = rule_buckets.remove(&b) {
            let count = entries.len() as u32;
            let bytes = serde_json::to_vec(&entries)?;
            raw_shards.push((
                ShardKey {
                    kind: ShardKind::RulesByPrefix,
                    bucket: b,
                },
                count,
                bytes,
            ));
        }
    }

    if !bigrams.is_empty() {
        let mut map: HashMap<String, Vec<(String, u32)>> = HashMap::new();
        for (w1, w2, f) in bigrams {
            map.entry(w1.to_lowercase())
                .or_default()
                .push((w2.to_lowercase(), *f));
        }
        let bytes = encode_bigrams_v3(&map)?;
        raw_shards.push((
            ShardKey {
                kind: ShardKind::Bigrams,
                bucket: 0,
            },
            bigrams.len() as u32,
            bytes,
        ));
    }

    let mut clean_guards: Vec<String> = homograph_guards
        .iter()
        .map(|g| g.trim().to_lowercase())
        .filter(|g| !g.is_empty())
        .collect();
    clean_guards.sort();
    clean_guards.dedup();

    if !clean_guards.is_empty() {
        let bytes = serde_json::to_vec(&clean_guards)?;
        raw_shards.push((
            ShardKey {
                kind: ShardKind::HomographGuards,
                bucket: 0,
            },
            clean_guards.len() as u32,
            bytes,
        ));
    }

    let mut final_meta = metadata.clone();
    final_meta.total_homograph_guards = clean_guards.len();
    let meta_raw = serde_json::to_vec(&final_meta)?;
    let meta_comp = compress_bytes(&meta_raw, codec)?;

    // Compress all shards and compute offsets
    let table_offset = HEADER_LEN + meta_comp.len();
    let mut data_offset = (table_offset + raw_shards.len() * SHARD_ENTRY_LEN) as u64;

    let mut index_entries = Vec::with_capacity(raw_shards.len());
    let mut comp_payloads = Vec::with_capacity(raw_shards.len());

    for (key, count, uncomp) in raw_shards {
        let crc = crc32_of(&uncomp);
        let comp = compress_bytes(&uncomp, codec)?;
        index_entries.push(ShardIndexEntry {
            key,
            offset: data_offset,
            compressed_len: comp.len() as u32,
            uncompressed_len: uncomp.len() as u32,
            entry_count: count,
            crc32: crc,
        });
        data_offset += comp.len() as u64;
        comp_payloads.push(comp);
    }

    // Build 40-byte header
    let mut header = [0u8; HEADER_LEN];
    header[0..8].copy_from_slice(ACPK_MAGIC);
    header[8..10].copy_from_slice(&ACPK_VERSION.to_le_bytes());
    header[10] = codec as u8;
    header[11] = flags;
    let lang_bytes = final_meta.language_code.as_bytes();
    let copy_len = lang_bytes.len().min(16);
    header[12..12 + copy_len].copy_from_slice(&lang_bytes[..copy_len]);
    header[28..32].copy_from_slice(&(meta_comp.len() as u32).to_le_bytes());
    header[32..36].copy_from_slice(&(index_entries.len() as u32).to_le_bytes());
    let hdr_crc = crc32_of(&header[0..36]);
    header[36..40].copy_from_slice(&hdr_crc.to_le_bytes());

    let mut file = File::create(path)?;
    file.write_all(&header)?;
    file.write_all(&meta_comp)?;
    for entry in &index_entries {
        let mut row = [0u8; SHARD_ENTRY_LEN];
        row[0] = entry.key.kind as u8;
        row[1..3].copy_from_slice(&entry.key.bucket.to_le_bytes());
        row[3] = 0;
        row[4..12].copy_from_slice(&entry.offset.to_le_bytes());
        row[12..16].copy_from_slice(&entry.compressed_len.to_le_bytes());
        row[16..20].copy_from_slice(&entry.uncompressed_len.to_le_bytes());
        row[20..24].copy_from_slice(&entry.entry_count.to_le_bytes());
        row[24..28].copy_from_slice(&entry.crc32.to_le_bytes());
        file.write_all(&row)?;
    }
    for payload in comp_payloads {
        file.write_all(&payload)?;
    }
    file.sync_all()?;
    Ok(())
}

/// Computes the deterministic shard bucket for an explicit rule source string.
pub fn prefix_bucket(word: &str) -> u16 {
    match word.chars().next() {
        Some(c) if c.is_ascii_alphabetic() => c.to_ascii_lowercase() as u16,
        _ => b'_' as u16,
    }
}

pub(crate) fn crc32_of(data: &[u8]) -> u32 {
    let mut h = Crc32::new();
    h.update(data);
    h.finalize()
}

pub(crate) fn compress_bytes(data: &[u8], codec: CompressionCodec) -> PackResult<Vec<u8>> {
    match codec {
        CompressionCodec::Raw => Ok(data.to_vec()),
        CompressionCodec::Zlib => {
            let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
            enc.write_all(data)?;
            Ok(enc.finish()?)
        }
    }
}

pub(crate) fn decompress_bytes(
    data: &[u8],
    codec: CompressionCodec,
    expected_uncompressed_len: usize,
    verify_exact_len: bool,
) -> PackResult<Vec<u8>> {
    if expected_uncompressed_len > MAX_SHARD_UNCOMPRESSED_BYTES {
        return Err(PackError::ShardTooLarge(expected_uncompressed_len));
    }
    let out = match codec {
        CompressionCodec::Raw => {
            if data.len() > MAX_SHARD_UNCOMPRESSED_BYTES {
                return Err(PackError::ShardTooLarge(data.len()));
            }
            data.to_vec()
        }
        CompressionCodec::Zlib => {
            let dec = ZlibDecoder::new(data);
            let mut buf =
                Vec::with_capacity(expected_uncompressed_len.min(MAX_PREALLOC_HINT_BYTES));
            let mut limited = dec.take((MAX_SHARD_UNCOMPRESSED_BYTES as u64) + 1);
            limited.read_to_end(&mut buf)?;
            if buf.len() > MAX_SHARD_UNCOMPRESSED_BYTES {
                return Err(PackError::ShardTooLarge(buf.len()));
            }
            buf
        }
    };
    if verify_exact_len && out.len() != expected_uncompressed_len {
        return Err(PackError::LengthMismatch {
            expected: expected_uncompressed_len,
            actual: out.len(),
        });
    }
    Ok(out)
}

/// Reads the header, metadata, and shard directory table of an `.acpack` file
/// WITHOUT decompressing any vocabulary or rule shards.
/// Strictly validates file bounds, compressed/uncompressed limits, and shard key uniqueness.
pub fn read_pack_index(
    file: &mut File,
) -> PackResult<(
    u16,
    CompressionCodec,
    PackMetadata,
    HashMap<ShardKey, ShardIndexEntry>,
)> {
    let file_len = file.metadata()?.len();
    if file_len < HEADER_LEN as u64 {
        return Err(PackError::InvalidHeader);
    }

    file.seek(SeekFrom::Start(0))?;
    let mut header = [0u8; HEADER_LEN];
    file.read_exact(&mut header)?;

    if &header[0..8] != ACPK_MAGIC {
        return Err(PackError::InvalidHeader);
    }
    let stored_crc = u32::from_le_bytes([header[36], header[37], header[38], header[39]]);
    let calc_crc = crc32_of(&header[0..36]);
    if stored_crc != calc_crc {
        return Err(PackError::ChecksumMismatch {
            expected: stored_crc,
            actual: calc_crc,
        });
    }

    let version = u16::from_le_bytes([header[8], header[9]]);
    if version != ACPK_VERSION_V1 && version != ACPK_VERSION_V2 && version != ACPK_VERSION {
        return Err(PackError::UnsupportedVersion(version));
    }
    let codec = CompressionCodec::try_from(header[10])?;
    let meta_len = u32::from_le_bytes([header[28], header[29], header[30], header[31]]) as usize;
    let shard_count = u32::from_le_bytes([header[32], header[33], header[34], header[35]]) as usize;

    if meta_len > 1024 * 1024 || shard_count > 4096 {
        return Err(PackError::InvalidHeader);
    }

    let dir_end = (HEADER_LEN as u64)
        .checked_add(meta_len as u64)
        .and_then(|v| v.checked_add((shard_count as u64).saturating_mul(SHARD_ENTRY_LEN as u64)))
        .ok_or(PackError::InvalidHeader)?;
    if dir_end > file_len {
        return Err(PackError::InvalidHeader);
    }

    let mut meta_comp = vec![0u8; meta_len];
    file.read_exact(&mut meta_comp)?;
    let meta_hint = meta_len.saturating_mul(4).min(MAX_SHARD_UNCOMPRESSED_BYTES);
    let meta_raw = decompress_bytes(&meta_comp, codec, meta_hint, false)?;
    let metadata: PackMetadata = serde_json::from_slice(&meta_raw)?;

    let mut index = HashMap::with_capacity(shard_count);
    let mut row = [0u8; SHARD_ENTRY_LEN];
    for _ in 0..shard_count {
        file.read_exact(&mut row)?;
        let kind = ShardKind::try_from(row[0])?;
        let bucket = u16::from_le_bytes([row[1], row[2]]);
        let offset = u64::from_le_bytes([
            row[4], row[5], row[6], row[7], row[8], row[9], row[10], row[11],
        ]);
        let compressed_len = u32::from_le_bytes([row[12], row[13], row[14], row[15]]);
        let uncompressed_len = u32::from_le_bytes([row[16], row[17], row[18], row[19]]);
        let entry_count = u32::from_le_bytes([row[20], row[21], row[22], row[23]]);
        let crc32 = u32::from_le_bytes([row[24], row[25], row[26], row[27]]);

        // Strict pre-allocation security bounds (prevents OOM DoS & out-of-bounds seeks)
        if compressed_len as usize > MAX_SHARD_COMPRESSED_BYTES {
            return Err(PackError::ShardTooLarge(compressed_len as usize));
        }
        if uncompressed_len as usize > MAX_SHARD_UNCOMPRESSED_BYTES {
            return Err(PackError::ShardTooLarge(uncompressed_len as usize));
        }
        let end = offset
            .checked_add(compressed_len as u64)
            .ok_or(PackError::InvalidHeader)?;
        if offset < dir_end || end > file_len {
            return Err(PackError::InvalidHeader);
        }

        let key = ShardKey { kind, bucket };
        if index.contains_key(&key) {
            return Err(PackError::InvalidHeader);
        }
        index.insert(
            key,
            ShardIndexEntry {
                key,
                offset,
                compressed_len,
                uncompressed_len,
                entry_count,
                crc32,
            },
        );
    }

    Ok((version, codec, metadata, index))
}
