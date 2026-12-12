#!/usr/bin/env python3
"""
Reproducible ACPK1 (v2 sub-sharded) binary dictionary pack compiler, verifier, and empirical benchmark.

Generates binary-compatible `.acpack` files matching `crates/ac-dictpack/src/format.rs` (ACPK_VERSION = 3):
  - 40-byte header with magic `ACPK1\0\0\0`, version=2, codec=1 (Zlib), lang tag, CRC32
  - Compressed metadata JSON
  - 28-byte shard directory rows (kind, bucket, offset, comp_len, uncomp_len, count, crc32)
  - Independently zlib-compressed shard payloads:
      * VocabByLen (v2): bucket = (min(len(w), 16) << 5) | first_letter_idx (0..25 for a..z, 26 otherwise)
      * RulesByPrefix: bucket = ord(first_ascii_lower) or ord('_')
      * Bigrams: bucket = 0
      * HomographGuards: sorted deduplicated lowercase list, bucket = 0
"""

import json
import random
import struct
import tempfile
import time
import zlib
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DATASETS_DIR = ROOT / "datasets"
OUT_DIR = ROOT / "Dictionaries" / "Languages"

ACPK_MAGIC = b"ACPK1\x00\x00\x00"
ACPK_VERSION = 3
FLAG_PROTECT_ONLY = 1
CODEC_ZLIB = 1
SHARD_VOCAB = 1
SHARD_RULES = 2
SHARD_BIGRAMS = 3
SHARD_HOMOGRAPHS = 4


# --------------------------------------------------------------------------------------
# v3 compact payloads (must stay byte-compatible with crates/ac-dictpack/src/format.rs)
# --------------------------------------------------------------------------------------
import math as _math


def quantize_freq(f: int) -> int:
    """0 -> 0; 1..16 exact; above: 16 + floor(log2(f/16) * 7.5 + 0.5) (<= 226 for u32::MAX); decoded value within ~5 %."""
    if f <= 0:
        return 0
    if f <= 16:
        return f
    return max(17, min(255, int(16 + _math.floor(_math.log2(f / 16.0) * 7.5 + 0.5))))


def dequantize_freq(q: int) -> int:
    if q <= 16:
        return q
    return max(1, min(U32_MAX, int(round(16.0 * 2.0 ** ((q - 16) / 7.5)))))


def _varint(v: int) -> bytes:
    out = bytearray()
    while v >= 0x80:
        out.append((v & 0x7F) | 0x80)
        v >>= 7
    out.append(v)
    return bytes(out)


def _read_varint(b: bytes, pos: int):
    v = 0
    for shift in range(0, 70, 7):
        byte = b[pos]
        pos += 1
        v |= (byte & 0x7F) << shift
        if not byte & 0x80:
            return v, pos
    raise ValueError("bad varint")


def encode_vocab_v3(entries) -> bytes:
    """entries: [[word, freq]] sorted ascending by UTF-8 bytes. Front-coded, 1-byte log frequency."""
    out = bytearray(_varint(len(entries)))
    prev = b""
    for w, f in entries:
        wb = w.encode("utf-8")
        p = 0
        lim = min(len(wb), len(prev), 255)
        while p < lim and wb[p] == prev[p]:
            p += 1
        while p > 0 and p < len(wb) and (wb[p] & 0xC0) == 0x80:  # never split a UTF-8 character
            p -= 1
        suffix = wb[p:]
        if len(suffix) > 255:
            raise ValueError(f"word too long for v3 shard: {w[:20]}...")
        out += bytes([p, len(suffix)]) + suffix + bytes([quantize_freq(int(f))])
        prev = wb
    return bytes(out)


def decode_vocab_v3(b: bytes):
    count, pos = _read_varint(b, 0)
    out, prev = [], b""
    for _ in range(count):
        p, sl = b[pos], b[pos + 1]
        pos += 2
        w = prev[:p] + b[pos:pos + sl]
        pos += sl
        q = b[pos]
        pos += 1
        out.append((w.decode("utf-8"), dequantize_freq(q)))
        prev = w
    assert pos == len(b), "trailing bytes in v3 vocab shard"
    return out


def encode_bigrams_v3(bg_map: dict) -> bytes:
    out = bytearray(_varint(len(bg_map)))
    for k in sorted(bg_map):
        kb = k.encode("utf-8")
        out += _varint(len(kb)) + kb + _varint(len(bg_map[k]))
        for w2, f in bg_map[k]:
            wb = w2.encode("utf-8")
            out += _varint(len(wb)) + wb + bytes([quantize_freq(int(f))])
    return bytes(out)


def prefix_bucket(word: str) -> int:
    if word and word[0].isascii() and word[0].isalpha():
        return ord(word[0].lower())
    return ord("_")


def vocab_sub_bucket(word_lower: str) -> int:
    len_bucket = min(len(word_lower), 16)
    if word_lower and word_lower[0].isascii() and word_lower[0].isalpha():
        first_idx = ord(word_lower[0].lower()) - ord("a")
    else:
        first_idx = 26
    return (len_bucket << 5) | first_idx



# --------------------------------------------------------------------------------------
# Multi-source ingestion (datasets/<lang>/ingest/*) merged on top of the curated source.json
# --------------------------------------------------------------------------------------
import re as _re

# Rule categories whose curated rules are explicit decisions that deliberately override a
# vocabulary entry (the vocabulary word is removed). Every other curated rule whose source is
# already a valid word is DROPPED and reported (never shadow valid words).
OVERRIDE_VOCAB_CATEGORIES = {"apostrophe_contractions", "common_word_slips"}
LANG_WORD_RE = {
    "en-US": _re.compile(r"^[a-z]+(?:'[a-z]+)?$"),
    "hi-Latn": _re.compile(r"^[a-z]+(?:'[a-z]+)?$"),
}
# A rules-only pack has no vocabulary of its own: its rule targets take their frequency from the base
# language dataset (so the pack never inflates ranking) and fall back to the floor only when absent.
TARGET_FREQ_REFERENCE = {"en-US-rules": "en-US", "en-US-med": "en-US"}
TARGET_FREQ_FLOOR = 300000  # curated rule targets are asserted valid; guaranteed in vocab
MAX_BIGRAMS = 150_000
MAX_WORD_LEN = 40
U32_MAX = 4_294_967_295
# Source counts (e.g. Google Ngram: 23,135,851,162 for "the") exceed the pack format's u32.
# Ingested counts are divided by this constant, preserving ranking and relative magnitude.
# Only RELATIVE frequency matters to the engine (log-normalised), never the absolute value.
FREQ_DIVISOR = 8


BIGRAM_FREQ_DIVISOR = 64  # bigram counts are ~10x larger than unigram counts


def scale_freq(count: int, divisor: int = FREQ_DIVISOR) -> int:
    return max(1, min(U32_MAX, count // divisor))


def _read_lines(path):
    # utf-8-sig: the upstream SymSpell file starts with a BOM
    with open(path, encoding="utf-8-sig") as fh:
        for line in fh:
            line = line.rstrip("\n")
            # "# " = comment; "## " = category header (needed by the rules parser)
            if line and not line.startswith("# ") and line != "#":
                yield line


def collect_rule_sources(lang_dir: Path) -> set:
    """All rule SOURCES (seed + curated ingest) of one language dataset directory."""
    out = set()
    seed = lang_dir / "source.json"
    if seed.exists():
        for r in json.loads(seed.read_text(encoding="utf-8")).get("rules", []):
            out.add(r["source"].strip().lower())
    for f in sorted((lang_dir / "ingest").glob("rules*.txt")) if (lang_dir / "ingest").is_dir() else []:
        for line in _read_lines(f):
            for tok in line.split():
                if ">" in tok and not tok.startswith("#"):
                    out.add(tok.split(">", 1)[0].lower())
    return out


def foreign_rule_sources(lang: str) -> set:
    out = set()
    for d in sorted(DATASETS_DIR.iterdir()):
        if d.is_dir() and d.name != lang:
            out |= collect_rule_sources(d)
    return out


_REF_CACHE = {}


def reference_freqs(lang: str) -> dict:
    base = TARGET_FREQ_REFERENCE.get(lang)
    if not base:
        return {}
    if base not in _REF_CACHE:
        m = {}
        for f in sorted((DATASETS_DIR / base / "ingest").glob("unigram*.txt")):
            for line in _read_lines(f):
                p = line.split()
                if len(p) >= 2 and p[1].isdigit():
                    m[p[0].lower()] = max(m.get(p[0].lower(), 0), scale_freq(int(p[1])))
        _REF_CACHE[base] = m
    return _REF_CACHE[base]


def load_ingest(lang: str, lang_dir: Path, seed_vocab: dict):
    """Returns (vocab_map, bigrams, rules, report) from ingest/*.txt files."""
    ing = lang_dir / "ingest"
    report = {"dropped_words": [], "dropped_rules": [], "added_targets": [], "vocab_files": {}}
    vocab = {}
    word_re = LANG_WORD_RE.get(lang, LANG_WORD_RE["en-US"])
    if not ing.is_dir():
        return vocab, [], [], report
    for f in sorted(ing.glob("unigram*.txt")):
        n = 0
        for line in _read_lines(f):
            parts = line.split()
            if len(parts) < 2 or not parts[1].isdigit():
                continue
            w = parts[0].lower()
            if len(w) > MAX_WORD_LEN or not word_re.match(w):
                report["dropped_words"].append(w)
                continue
            if len(w) == 1 and w not in ("a", "i") and lang == "en-US":
                report["dropped_words"].append(w)
                continue
            # Count 0 = protect-only word: valid (never changed) but never offered as a fix.
            c = int(parts[1])
            vocab[w] = max(vocab.get(w, 0), scale_freq(c) if c else 0)
            n += 1
        report["vocab_files"][f.name] = n
    # optional variant files: "canonical<TAB>variant,variant,..." (all spellings are VALID words)
    for f in sorted(ing.glob("variants*.tsv")):
        n = 0
        for line in _read_lines(f):
            cols = line.split("\t")
            if len(cols) < 3 or not cols[1].isdigit():
                continue
            freq = int(cols[1])
            for i, v in enumerate([cols[0]] + [x for x in cols[2].split(",") if x]):
                v = v.strip().lower()
                if v and word_re.match(v) and len(v) <= MAX_WORD_LEN:
                    vf = freq if i == 0 else max(1, freq // (3 + i))
                    vocab[v] = max(vocab.get(v, 0), vf)
                    n += 1
        report["vocab_files"][f.name] = n
    # curated rules
    rules, seen = [], set()
    for f in sorted(ing.glob("rules*.txt")):
        cat = "curated"
        for line in _read_lines(f):
            line = line.strip()
            if line.startswith("## "):
                cat = line[3:].strip()
                continue
            for tok in line.split():
                if ">" not in tok:
                    continue
                src, rep = tok.split(">", 1)
                src, rep = src.lower(), rep.replace("_", " ")
                if not src or not rep or src == rep.lower() or src in seen:
                    continue
                seen.add(src)
                rules.append({"id": f"{lang}:{cat}:{src}", "source": src, "replacement": rep,
                              "case_mode": "case_preserving", "enabled": True, "priority": 0,
                              "category": cat, "provenance": f"curated:{f.name}"})
    # A spelling that is a typo-rule SOURCE of another language must not become valid here
    # (cross-language shadowing); the other language's explicit rule wins.
    foreign = foreign_rule_sources(lang)
    for w in [w for w in vocab if w in foreign]:
        vocab.pop(w)
        report["dropped_words"].append(f"{w} (is a typo-rule source in another language)")
    # merged view of "valid words" = seed + ingested
    merged = dict(seed_vocab)
    for w, fr in vocab.items():
        merged[w] = max(merged.get(w, 0), fr)
    kept = []
    for r in rules:
        src = r["source"]
        if src in merged:
            if r["category"] in OVERRIDE_VOCAB_CATEGORIES:
                merged.pop(src, None)
                report["dropped_words"].append(f"{src} (overridden by explicit rule)")
            else:
                report["dropped_rules"].append(f"{src}>{r['replacement']} (source is a valid word)")
                continue
        for tw in r["replacement"].split():
            tw = tw.lower()
            if tw not in merged:
                merged[tw] = reference_freqs(lang).get(tw, TARGET_FREQ_FLOOR)
                report["added_targets"].append(tw)
        kept.append(r)
    # bigrams: both words must be valid vocabulary; keep the most frequent
    bigrams = []
    for f in sorted(ing.glob("bigram*.txt")):
        for line in _read_lines(f):
            p = line.split()
            if len(p) == 3 and p[2].isdigit() and p[0] in merged and p[1] in merged:
                bigrams.append((p[0], p[1], scale_freq(int(p[2]), BIGRAM_FREQ_DIVISOR)))
    bigrams.sort(key=lambda x: -x[2])
    bigrams = bigrams[:MAX_BIGRAMS]
    return merged, bigrams, kept, report


def build_acpack(source_json: Path, out_path: Path, flags: int = 0) -> dict:
    data = json.loads(source_json.read_text(encoding="utf-8"))
    meta_in = data["metadata"]
    vocab = data.get("vocab", [])
    rules = data.get("rules", [])
    bigrams = data.get("bigrams", [])
    homographs = data.get("homograph_guards", [])

    # Merge ingested sources (datasets/<lang>/ingest) on top of the curated seed.
    seed_map = {}
    for w, freq in vocab:
        wl = w.strip().lower()
        if wl:
            seed_map[wl] = max(seed_map.get(wl, 0), int(freq))
    ing_vocab, ing_bigrams, ing_rules, ing_report = load_ingest(
        meta_in["language_code"], source_json.parent, seed_map)
    if ing_vocab:
        vocab = [[w, f] for w, f in ing_vocab.items()]
        # Seed rules that rewrite an ATTESTED spelling variant (e.g. kyaa->kya) are dropped:
        # variants are valid words; the engine must not standardise a user's spelling.
        kept_seed, variant_dropped = [], []
        for r in rules:
            if r["source"].strip().lower() in ing_vocab:
                variant_dropped.append(f"{r['source']}>{r['replacement']} (attested spelling variant)")
            else:
                kept_seed.append(r)
        rules = kept_seed
        ing_report["dropped_rules"].extend(variant_dropped)
        seed_rule_sources = {r["source"].strip().lower() for r in rules}
        rules = list(rules) + [r for r in ing_rules if r["source"] not in seed_rule_sources]
        # A pair in both keeps the larger count: the few seed pairs carry small placeholder
        # counts (`of the` 48,000) on another scale than the ingested corpus counts.
        ing_bg = {(a, b): f for a, b, f in ing_bigrams}
        seen_bg = {(a.lower(), b.lower()) for a, b, _ in bigrams}
        bigrams = [
            (a, b, max(int(f), ing_bg.get((a.lower(), b.lower()), 0))) for a, b, f in bigrams
        ] + [b for b in ing_bigrams if (b[0], b[1]) not in seen_bg]
        (source_json.parent / "ingest" / "BUILD_REPORT.json").write_text(
            json.dumps({k: (v if k == "vocab_files" else sorted(set(v))[:2000])
                        for k, v in ing_report.items()}, indent=1, ensure_ascii=False) + "\n",
            encoding="utf-8")

    # Normalize & deduplicate vocab (keeping highest frequency)
    vocab_map = {}
    for w, freq in vocab:
        wl = w.strip().lower()
        if wl:
            vocab_map[wl] = max(vocab_map.get(wl, 0), int(freq))

    # Validate rules for conflicts/duplicates/valid-word collisions
    rule_sources = set()
    clean_rules = []
    for r in rules:
        src = r["source"].strip().lower()
        rep = r["replacement"].strip()
        if not src or not rep or src == rep.lower():
            continue
        if src in rule_sources:
            raise ValueError(f"Duplicate/conflicting rule source '{src}' in {source_json}")
        if src in vocab_map:
            raise ValueError(f"Rule source '{src}' collides with valid vocab in {source_json}")
        rule_sources.add(src)
        clean_rules.append(r)

    for w, f in vocab_map.items():
        if not 0 <= f <= U32_MAX:
            raise ValueError(f"frequency out of u32 range for '{w}': {f}")
    for _a, _b, f in bigrams:
        if not 0 <= int(f) <= U32_MAX:
            raise ValueError(f"bigram frequency out of u32 range: {f}")

    # Partition vocab by v2 (char_len_clamped, first_letter) sub-bucket
    v_buckets = defaultdict(list)
    for w, freq in vocab_map.items():
        v_buckets[vocab_sub_bucket(w)].append([w, freq])

    # Partition rules by first ASCII letter
    r_buckets = defaultdict(list)
    for r in clean_rules:
        r_buckets[prefix_bucket(r["source"])].append(r)

    raw_shards = []
    for b in sorted(v_buckets.keys()):
        entries = sorted(v_buckets[b], key=lambda x: x[0])
        payload = encode_vocab_v3(entries)
        raw_shards.append((SHARD_VOCAB, b, len(entries), payload))

    for b in sorted(r_buckets.keys()):
        entries = r_buckets[b]
        payload = json.dumps(entries, separators=(",", ":"), ensure_ascii=False).encode("utf-8")
        raw_shards.append((SHARD_RULES, b, len(entries), payload))

    if bigrams:
        bg_map = defaultdict(list)
        for w1, w2, f in bigrams:
            bg_map[w1.lower()].append([w2.lower(), int(f)])
        payload = encode_bigrams_v3(bg_map)
        raw_shards.append((SHARD_BIGRAMS, 0, len(bigrams), payload))

    clean_hg = sorted({h.strip().lower() for h in homographs if h.strip()})
    if clean_hg:
        payload = json.dumps(clean_hg, separators=(",", ":"), ensure_ascii=False).encode("utf-8")
        raw_shards.append((SHARD_HOMOGRAPHS, 0, len(clean_hg), payload))

    metadata = {
        "language_code": meta_in["language_code"],
        "display_name": meta_in["display_name"],
        "pack_version": meta_in["pack_version"],
        "license": meta_in["license"],
        "sources": meta_in["sources"],
        "total_vocab_words": len(vocab_map),
        "total_rules": len(clean_rules),
        "total_bigrams": len(bigrams),
        "total_homograph_guards": len(clean_hg),
    }

    meta_raw = json.dumps(metadata, separators=(",", ":"), ensure_ascii=False).encode("utf-8")
    meta_comp = zlib.compress(meta_raw, level=6)

    table_offset = 40 + len(meta_comp)
    data_offset = table_offset + len(raw_shards) * 28

    index_rows = []
    comp_payloads = []
    total_uncomp = len(meta_raw)
    total_comp = len(meta_comp)

    for kind, bucket, count, uncomp in raw_shards:
        crc = zlib.crc32(uncomp) & 0xFFFFFFFF
        comp = zlib.compress(uncomp, level=6)
        index_rows.append((kind, bucket, data_offset, len(comp), len(uncomp), count, crc))
        data_offset += len(comp)
        comp_payloads.append(comp)
        total_uncomp += len(uncomp)
        total_comp += len(comp)

    lang_bytes = metadata["language_code"].encode("utf-8")[:16].ljust(16, b"\x00")
    hdr_prefix = struct.pack(
        "<8sHBB16sII",
        ACPK_MAGIC,
        ACPK_VERSION,
        CODEC_ZLIB,
        flags | (FLAG_PROTECT_ONLY if meta_in.get("protect_only") else 0),
        lang_bytes,
        len(meta_comp),
        len(index_rows),
    )
    hdr_crc = zlib.crc32(hdr_prefix) & 0xFFFFFFFF
    header = hdr_prefix + struct.pack("<I", hdr_crc)
    assert len(header) == 40

    out_path.parent.mkdir(parents=True, exist_ok=True)
    with out_path.open("wb") as f:
        f.write(header)
        f.write(meta_comp)
        for kind, bucket, offset, clen, ulen, count, crc in index_rows:
            row = struct.pack("<BHBQIIII", kind, bucket, 0, offset, clen, ulen, count, crc)
            assert len(row) == 28
            f.write(row)
        for p in comp_payloads:
            f.write(p)

    file_size = out_path.stat().st_size
    return {
        "language_code": metadata["language_code"],
        "format_version": ACPK_VERSION,
        "out_file": str(out_path.relative_to(ROOT)) if out_path.is_relative_to(ROOT) else out_path.name,
        "shards": len(index_rows),
        "vocab_words": len(vocab_map),
        "rules": len(clean_rules),
        "homograph_guards": len(clean_hg),
        "uncompressed_bytes": total_uncomp,
        "compressed_file_bytes": file_size,
        "compression_ratio": round(total_uncomp / max(file_size, 1), 2),
    }


def verify_and_benchmark_pack(pack_path: Path, sample_words: list) -> dict:
    t0 = time.perf_counter()
    with pack_path.open("rb") as f:
        header = f.read(40)
        magic, ver, codec, _flags, lang_raw, meta_len, shard_count, hdr_crc = struct.unpack(
            "<8sHBB16sIII", header
        )
        assert magic == ACPK_MAGIC and ver == ACPK_VERSION and codec == CODEC_ZLIB
        assert (zlib.crc32(header[:36]) & 0xFFFFFFFF) == hdr_crc
        meta_comp = f.read(meta_len)
        meta = json.loads(zlib.decompress(meta_comp).decode("utf-8"))
        index = {}
        for _ in range(shard_count):
            kind, bucket, _res, offset, clen, ulen, count, crc = struct.unpack("<BHBQIIII", f.read(28))
            assert (kind, bucket) not in index, "Duplicate shard key"
            index[(kind, bucket)] = (offset, clen, ulen, count, crc)
        open_us = (time.perf_counter() - t0) * 1e6

        cache = {}
        cold_us = []
        warm_us = []
        for w in sample_words:
            wl = w.lower()
            key = (SHARD_VOCAB, vocab_sub_bucket(wl))
            t1 = time.perf_counter()
            if key not in cache and key in index:
                off, clen, ulen, _cnt, crc = index[key]
                f.seek(off)
                raw = zlib.decompress(f.read(clen))
                assert len(raw) == ulen
                assert (zlib.crc32(raw) & 0xFFFFFFFF) == crc
                cache[key] = dict(decode_vocab_v3(raw))
                cold_us.append((time.perf_counter() - t1) * 1e6)
            else:
                _ = cache.get(key, {}).get(wl)
                warm_us.append((time.perf_counter() - t1) * 1e6)

    cold_us.sort()
    warm_us.sort()
    return {
        "language_code": meta["language_code"],
        "open_index_us": round(open_us, 1),
        "cold_shard_p50_us": round(cold_us[len(cold_us) // 2], 1) if cold_us else 0.0,
        "cold_shard_p95_us": round(cold_us[int(len(cold_us) * 0.95)], 1) if cold_us else 0.0,
        "warm_cache_p50_us": round(warm_us[len(warm_us) // 2], 2) if warm_us else 0.0,
        "shards_loaded": len(cache),
        "total_shards": shard_count,
    }


def benchmark_scale_82k_envelope() -> dict:
    """Empirical v2 sub-sharded container benchmark at realistic 82,765-word SymSpell/SCOWL scale."""
    with tempfile.TemporaryDirectory() as td:
        td_path = Path(td)
        rng = random.Random(42)
        letters = "etaoinshrdlcumwfgypbvkjxqz"
        weights = [12.7, 9.1, 8.2, 7.5, 7.0, 6.7, 6.3, 6.1, 6.0, 4.3, 4.0, 2.8, 2.8, 2.4, 2.4, 2.2, 2.0, 2.0, 1.9, 1.5, 1.0, 0.8, 0.2, 0.2, 0.1, 0.1]
        len_dist = {3: 1500, 4: 4500, 5: 8500, 6: 11500, 7: 13000, 8: 12500, 9: 10500, 10: 8000, 11: 5500, 12: 3500, 13: 2000, 14: 1765}
        vocab = []
        seen = set()
        for L, count in len_dist.items():
            target = len(seen) + count
            while len(seen) < target:
                w = "".join(rng.choices(letters, weights=weights, k=L))
                if w not in seen:
                    seen.add(w)
                    vocab.append([w, rng.randint(1, 100000)])

        src = td_path / "scale82k.json"
        src.write_text(
            json.dumps(
                {
                    "metadata": {
                        "language_code": "en-BENCH",
                        "display_name": "82k Scale v2 Sub-Sharded Benchmark",
                        "pack_version": "2.0.0-bench",
                        "license": "internal-bench",
                        "sources": [],
                    },
                    "vocab": vocab,
                    "rules": [],
                    "bigrams": [],
                    "homograph_guards": [],
                }
            ),
            encoding="utf-8",
        )
        out = td_path / "scale82k.acpack"
        build_stats = build_acpack(src, out)
        # Sample 40 distinct words (cold) + 40 repeated hits (warm)
        sample_cold = [vocab[i * 2000][0] for i in range(40)]
        probes = sample_cold + sample_cold
        run_stats = verify_and_benchmark_pack(out, probes)
        return {**build_stats, **run_stats}


def main():
    results = []
    langs = [
        ("en-US", ["the", "hello", "application", "the", "hello"]),
        ("hi-Latn", ["hai", "kya", "bahut", "theek", "theke", "hai", "kya"]),
    ]
    langs.append(("en-US-rules", ["receive", "definitely", "accommodate"]))
    langs.append(("en-US-tech", ["backend", "oauth", "postgres"]))
    langs.append(("en-US-med", ["paracetamol", "haemoglobin", "tachycardia"]))
    if (DATASETS_DIR / "hi-Latn-ext" / "source.json").exists():
        langs.append(("hi-Latn-ext", ["aap", "kahan", "kyunki"]))
    optional = []
    if (DATASETS_DIR / "hi-Latn-ambig" / "source.json").exists():
        optional.append(("hi-Latn-ambig", ["aise", "hamara"]))
    for lang, probes in optional:
        out = ROOT / "Dictionaries" / "Optional" / f"{lang}.acpack"
        b = build_acpack(DATASETS_DIR / lang / "source.json", out)
        results.append({**b, **verify_and_benchmark_pack(out, probes)})
    for lang, probes in langs:
        src = DATASETS_DIR / lang / "source.json"
        out = OUT_DIR / f"{lang}.acpack"
        b = build_acpack(src, out)
        v = verify_and_benchmark_pack(out, probes)
        results.append({**b, **v})

    scale = benchmark_scale_82k_envelope()
    report = {"packs": results, "scale_82k_v2_benchmark": scale}
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    main()
