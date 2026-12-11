#!/usr/bin/env python3
"""Builds the inputs of the English medical sub-pack (`en-US-med`) from committed data only.

Inputs (all committed, so the build is offline and deterministic):
  datasets/en-US-med/ingest/curated/*.txt   hand-curated MBBS vocabulary by subject (original work)
  datasets/en-US-med/ingest/typo_stems_med.txt  curated real-world medical misspellings (original work)
  datasets/en-US-med/ingest/source_tokens.tsv   token counts from open vocabularies
                                                (scripts/fetch_medical_sources.py; CC0 / CC BY / public domain)
Outputs (consumed by scripts/build_dictpacks.py):
  datasets/en-US-med/ingest/unigram_med.txt     valid medical words + frequency
  datasets/en-US-med/ingest/rules_med.txt       explicit misspelling -> medical term rules
  datasets/en-US-med/ingest/provenance.tsv      where every word came from
  datasets/en-US-med/ingest/MED_REPORT.json     counts and every drop reason

Precision policy (medical words must never be "corrected" into ordinary English and vice versa):
  * every curated word is kept as a valid word, so no English/Wikipedia rule or fuzzy match rewrites it;
  * a word from an ontology/drug list is only kept when it is well attested and does NOT look like a
    misspelling of an English word, a Hinglish word, another medical word, or a known human typo
    (Wikipedia list), because a valid word also stops the engine fixing that typo;
  * a rule is kept only when its typo is not a valid word in ANY pack (English, medical, Hinglish),
    is not a typo already handled by an English rule, and maps to exactly one medical term.
"""
import json
import re
import sys
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DS = ROOT / "datasets"
MED = DS / "en-US-med" / "ingest"
WORD = re.compile(r"^[a-z]+$")

CURATED_FREQ = 200_000   # raw 82k-list scale (builder divides by 8): about the English median
SOURCE_FREQ = 30_000     # about the English 25th percentile: never outranks common English words
MIN_SOURCE_LEN = 6
COMMON_EN_FREQ = 500_000  # raw count; about the top 20k English words
# British <-> American medical spellings: both forms are valid (Indian textbooks use British forms).
VARIANT_PAIRS = [("haem", "hem"), ("aemia", "emia"), ("aemic", "emic"), ("paed", "ped"), ("aetio", "etio"),
                 ("caesar", "cesar"), ("anaesth", "anesth"), ("gynae", "gyne"), ("faec", "fec"),
                 ("oedem", "edem"), ("oesoph", "esoph"), ("oestr", "estr"), ("foet", "fet"),
                 ("rrhoea", "rrhea"), ("pnoea", "pnea"), ("coeli", "celi"), ("isation", "ization"),
                 ("ischaem", "ischem"), ("leukaem", "leukem"), ("septicaem", "septicem"), ("hypoxaem", "hypoxem")]
PLURAL_SUFFIXES = [("oma", "omas"), ("cyte", "cytes"), ("blast", "blasts"), ("ectomy", "ectomies"),
                   ("otomy", "otomies"), ("ostomy", "ostomies"), ("plasty", "plasties"), ("scopy", "scopies"),
                   ("gram", "grams"), ("scope", "scopes"), ("ase", "ases"), ("itis", None)]


def lines(path):
    for line in path.read_text(encoding="utf-8-sig").splitlines():
        if line and not line.startswith("#"):
            yield line


def osa1(a, b):
    """True when a and b are within one Damerau (OSA) edit."""
    if a == b:
        return True
    la, lb = len(a), len(b)
    if abs(la - lb) > 1:
        return False
    i = 0
    while i < min(la, lb) and a[i] == b[i]:
        i += 1
    if la == lb:
        if a[i + 1:] == b[i + 1:]:
            return True
        return i + 1 < la and a[i] == b[i + 1] and a[i + 1] == b[i] and a[i + 2:] == b[i + 2:]
    if la > lb:
        return a[i + 1:] == b[i:]
    return a[i:] == b[i + 1:]


def deletes2(w):
    d1 = deletes1(w)
    return d1 | {x for d in d1 for x in deletes1(d)}


class Near2Index:
    """Is there a word within two OSA edits of x? (symmetric delete-2 candidates, then exact check)."""

    def __init__(self, words):
        self.idx = defaultdict(set)
        for w in words:
            for d in deletes2(w):
                self.idx[d].add(w)

    def near(self, x):
        cands = set()
        for d in deletes2(x):
            cands |= self.idx.get(d, set())
        return {w for w in cands if w != x and osa_dist(x, w) <= 2}


def osa_dist(a, b):
    prev2, prev = None, list(range(len(b) + 1))
    for i in range(1, len(a) + 1):
        cur = [i] + [0] * len(b)
        for j in range(1, len(b) + 1):
            cur[j] = min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + (a[i - 1] != b[j - 1]))
            if i > 1 and j > 1 and a[i - 1] == b[j - 2] and a[i - 2] == b[j - 1]:
                cur[j] = min(cur[j], prev2[j - 2] + 1)
        prev2, prev = prev, cur
    return prev[-1]


def deletes1(w):
    return {w[:i] + w[i + 1:] for i in range(len(w))} | {w}


class NearIndex:
    """Symmetric-delete index answering 'is there a word within one OSA edit of x?'."""

    def __init__(self, words):
        self.idx = defaultdict(set)
        for w in words:
            for d in deletes1(w):
                self.idx[d].add(w)

    def near(self, x):
        out = set()
        for d in deletes1(x):
            for w in self.idx.get(d, ()):
                if w != x and osa1(x, w):
                    out.add(w)
        return out


def load_freq_list(paths):
    m = {}
    for p in paths:
        for line in lines(p):
            parts = line.split()
            if len(parts) >= 2 and parts[1].isdigit():
                w = parts[0].lower()
                m[w] = max(m.get(w, 0), int(parts[1]))
    return m


def rule_sources(lang_dir):
    out = {}
    for f in sorted((lang_dir / "ingest").glob("rules*.txt")) if (lang_dir / "ingest").is_dir() else []:
        for line in lines(f):
            for tok in line.split():
                if ">" in tok:
                    s, t = tok.split(">", 1)
                    out[s.lower()] = t
    seed = lang_dir / "source.json"
    if seed.exists():
        for r in json.loads(seed.read_text(encoding="utf-8")).get("rules", []):
            out[r["source"].lower()] = r["replacement"]
    return out


def hinglish_words():
    out = set()
    for lang in ("hi-Latn", "hi-Latn-ext", "hi-Latn-ambig"):
        d = DS / lang
        seed = d / "source.json"
        if seed.exists():
            out |= {w.lower() for w, _ in json.loads(seed.read_text(encoding="utf-8")).get("vocab", [])}
        for f in sorted((d / "ingest").glob("*.tsv")) + sorted((d / "ingest").glob("unigram*.txt")):
            for line in lines(f):
                cols = line.split("\t") if "\t" in line else line.split()
                out.add(cols[0].lower())
                if len(cols) >= 3:
                    out |= {v.strip().lower() for v in cols[2].split(",") if v.strip()}
    return out


def variants(w, pairs=VARIANT_PAIRS):
    return {w.replace(brit, amer) for brit, amer in pairs if brit in w}


def is_inflection(a, b):
    """a and b differ only by a plural / adjectival ending (adhesion/adhesions): not a typo pair."""
    x, y = (a, b) if len(a) > len(b) else (b, a)
    return x[len(y):] in ("s", "e", "l", "c") and x.startswith(y)


def main():
    report = {"dropped_source_tokens": defaultdict(list), "dropped_rules": defaultdict(list)}
    english = load_freq_list(sorted((DS / "en-US/ingest").glob("unigram*.txt"))
                             + sorted((DS / "en-US-tech/ingest").glob("unigram*.txt")))
    en_seed = json.loads((DS / "en-US/source.json").read_text(encoding="utf-8"))
    for w, f in en_seed.get("vocab", []):
        english[w.lower()] = max(english.get(w.lower(), 0), f)
    en_rules = {}
    for d in ("en-US", "en-US-rules", "en-US-tech"):
        en_rules.update(rule_sources(DS / d))
    hing = hinglish_words()
    hing_rules = {}
    for d in ("hi-Latn", "hi-Latn-ext", "hi-Latn-ambig"):
        hing_rules.update(rule_sources(DS / d))
    wiki = {}
    msp = ROOT / "Dictionaries/Optional/en-US-msp/en-US-msp.tsv"
    if msp.exists():
        for line in lines(msp):
            c = line.split("\t")
            if len(c) >= 2:
                wiki[c[0].lower()] = c[1].lower()

    # ---- curated vocabulary -------------------------------------------------------------------
    curated, subject_of = {}, {}
    for f in sorted((MED / "curated").glob("*.txt")):
        for line in lines(f):
            for w in line.lower().split():
                if WORD.match(w):
                    curated[w] = CURATED_FREQ
                    subject_of.setdefault(w, f"curated:{f.stem}")
    derived = {}
    for w in list(curated):
        for v in variants(w):
            if v not in curated and WORD.match(v):
                derived[v] = (CURATED_FREQ, f"variant-of:{w}")
        for suf, plural in PLURAL_SUFFIXES:
            if plural and w.endswith(suf) and len(w) > len(suf) + 2:
                p = w[: -len(suf)] + plural
                if p not in curated:
                    derived[p] = (CURATED_FREQ // 2, f"plural-of:{w}")
    medical_pairs = [p for p in VARIANT_PAIRS if p[0] not in ("isation", "caesar")]
    for w in english:
        # "haem" only as the medical stem (haemorrhage, haematoma), never inside names (achaemenid)
        if w.find("haem") > 0 and not any(m in w for m in ("haemo", "haema", "aemia", "aemic")):
            continue
        if len(w) >= 6 and any(b in w for b, _ in medical_pairs):
            # stems such as oestr / foet / paed must START the word or follow a medical prefix
            # (shoestring must not yield "shestring")
            pairs = [(b, a) for b, a in medical_pairs
                     if b in w and (b in ("aemia", "aemic", "rrhoea", "pnoea", "haem")
                                    or re.match(r"^(|an|hypo|hyper|ortho|para|anti|post|pre|neo|peri)" + b, w))]
            for v in variants(w, pairs):
                if v not in english and v not in curated and WORD.match(v):
                    derived.setdefault(v, (CURATED_FREQ // 2, f"american-variant-of:{w}"))
    # a derived form must not be a typo someone else already corrects
    for w, (f, why) in derived.items():
        if w in en_rules or w in hing_rules or w in wiki:
            report["dropped_source_tokens"]["derived_is_known_typo"].append(w)
            continue
        curated.setdefault(w, f)
        subject_of.setdefault(w, why)

    med_typos = {t.split(">", 1)[0].lower() for line in lines(MED / "typo_stems_med.txt")
                 for t in line.split() if ">" in t}
    # ---- open-source tokens -------------------------------------------------------------------
    src_rows = {}
    header = None
    for line in (MED / "source_tokens.tsv").read_text(encoding="utf-8").splitlines():
        if line.startswith("# word"):
            header = line[2:].split("\t")[1:]
            continue
        if line.startswith("#") or not line:
            continue
        c = line.split("\t")
        src_rows[c[0]] = dict(zip(header, map(int, c[1:])))
    near_en = NearIndex([w for w, f in english.items() if len(w) >= 4])
    # Common English words (top ~20k): an ontology-only token within TWO edits of one would make
    # typos of that everyday word ambiguous (acustic: acoustic vs acustici), so such tokens are left out.
    near_common = Near2Index([w for w, f in english.items() if len(w) >= 4 and f >= COMMON_EN_FREQ])
    all_known = set(english) | set(curated)
    candidates = {}
    for w, counts in src_rows.items():
        total = sum(counts.values())
        if w in english or w in curated:
            continue
        why = None
        if not WORD.match(w) or len(w) < MIN_SOURCE_LEN or len(w) > 30:
            why = "shape"
        elif not re.search(r"[aeiouy]", w) or re.search(r"(.)\1\1", w):
            why = "shape"
        elif counts.get("fda", 0) == 0 and total < 2:
            why = "single_occurrence"
        elif w in en_rules or w in hing_rules or w in wiki or w in med_typos:
            why = "is_known_typo"
        elif {e for e in near_en.near(w) if not is_inflection(w, e)}:
            why = "one_edit_from_english"
        elif {e for e in near_common.near(w) if not is_inflection(w, e)}:
            why = "two_edits_from_common_english"
        if why:
            report["dropped_source_tokens"][why].append(w)
            continue
        candidates[w] = counts
    # Drop a source token that is one edit from a better-attested medical word (source typos such
    # as "kwashiokor"); keep both when each is well attested (e.g. ileal / ilial would both be >1).
    near_med = NearIndex(list(candidates) + list(curated))
    source_vocab = {}
    for w, counts in candidates.items():
        total = sum(counts.values())
        rivals = [r for r in near_med.near(w)
                  if r in curated or sum(candidates.get(r, {}).values()) > total]
        if rivals and (total < 3 or any(r in curated for r in rivals)):
            report["dropped_source_tokens"]["one_edit_from_medical_word"].append(f"{w}~{sorted(rivals)[0]}")
            continue
        source_vocab[w] = counts

    # ---- curated words: report (never silently drop) collisions with other packs --------------
    collisions = {}
    for w in curated:
        if w in en_rules:
            collisions[w] = f"English rule source ({w}>{en_rules[w]}); the English rule wins at build time"
        elif w in hing_rules:
            collisions[w] = f"Hinglish rule source ({w}>{hing_rules[w]})"
    report["curated_collisions"] = collisions

    vocab = {}
    prov = {}
    for w, f in curated.items():
        if w in english:
            continue  # already valid English; nothing to add
        vocab[w] = f
        prov[w] = subject_of[w]
    for w, counts in source_vocab.items():
        vocab[w] = SOURCE_FREQ
        prov[w] = "+".join(k for k, v in counts.items() if v)

    # ---- rules ------------------------------------------------------------------------------------
    stems = []
    for line in lines(MED / "typo_stems_med.txt"):
        for tok in line.split():
            if ">" in tok:
                t, c = tok.lower().split(">", 1)
                if t != c:
                    stems.append((t, c, "curated_medical_typos"))
    # Generated phonetic misspellings of long curated words (each must map to ONE target).
    gen = defaultdict(set)
    for w in curated:
        if len(w) < 8:
            continue
        forms = set()
        if "ph" in w:
            forms.add(w.replace("ph", "f", 1))
        if "rrh" in w:
            forms.add(w.replace("rrh", "rh", 1))
            forms.add(w.replace("rrh", "rr", 1))
        for m in re.finditer(r"([bcdfglmnprst])\1", w):
            forms.add(w[: m.start()] + w[m.start() + 1:])
        for f in forms:
            if f != w:
                gen[f].add(w)
    for t, targets in sorted(gen.items()):
        if len(targets) == 1:
            stems.append((t, next(iter(targets)), "generated_medical_typos"))
        else:
            report["dropped_rules"]["ambiguous_generated"].append(f"{t}>{sorted(targets)}")
    rules, seen = [], set()
    for t, c, cat in stems:
        tgt_words = c.replace("_", " ").split()
        why = None
        if not WORD.match(t) or t in seen:
            why = "duplicate_or_shape"
        elif t in english or t in vocab:
            why = "typo_is_a_valid_english_or_medical_word"
        elif t in hing and cat != "curated_medical_typos":
            why = "generated_typo_is_a_hinglish_word"
        elif t in en_rules or t in hing_rules:
            why = "already_an_english_or_hinglish_rule"
        elif not all(x in vocab or x in english for x in tgt_words):
            why = "target_not_valid"
        elif cat == "generated_medical_typos" and (near_en.near(t) - {c}):
            # the misspelling could just as well be a typo of an English word: leave it to fuzzy
            why = "generated_typo_near_english_word"
        if why:
            report["dropped_rules"][why].append(f"{t}>{c}")
            continue
        seen.add(t)
        rules.append((t, c, cat))

    # ---- write ------------------------------------------------------------------------------------
    out = ["# GENERATED by scripts/build_medical_pack.py - do not edit by hand. Count = raw 82k-list scale.",
           "# Curated MBBS vocabulary (original work) + filtered tokens of Disease Ontology (CC0), Uberon/FMA",
           "# (CC BY 3.0), Cell Ontology (CC BY 4.0) and Drugs@FDA (public domain). See provenance.tsv."]
    out += [f"{w} {f}" for w, f in sorted(vocab.items())]
    (MED / "unigram_med.txt").write_text("\n".join(out) + "\n", encoding="utf-8")
    rl = ["# GENERATED by scripts/build_medical_pack.py from typo_stems_med.txt + curated vocabulary.",
          "# Original work, MIT OR Apache-2.0. Do not edit by hand."]
    for cat in ("curated_medical_typos", "generated_medical_typos"):
        items = sorted((t, c) for t, c, k in rules if k == cat)
        rl.append(f"## {cat}")
        rl += [" ".join(f"{t}>{c}" for t, c in items[i:i + 6]) for i in range(0, len(items), 6)]
    (MED / "rules_med.txt").write_text("\n".join(rl) + "\n", encoding="utf-8")
    pv = ["# word\tsource"] + [f"{w}\t{prov[w]}" for w in sorted(prov)]
    (MED / "provenance.tsv").write_text("\n".join(pv) + "\n", encoding="utf-8")
    summary = {
        "curated_words": len(curated),
        "curated_already_english": sum(1 for w in curated if w in english),
        "source_tokens_kept": len(source_vocab),
        "vocab_written": len(vocab),
        "rules_written": len(rules),
        "rules_by_category": {c: sum(1 for r in rules if r[2] == c) for c in ("curated_medical_typos", "generated_medical_typos")},
        "dropped_source_tokens": {k: len(v) for k, v in report["dropped_source_tokens"].items()},
        "dropped_rules": {k: len(v) for k, v in report["dropped_rules"].items()},
        "curated_collisions": collisions,
    }
    full = {**summary, "examples": {
        "dropped_source_tokens": {k: v[:40] for k, v in report["dropped_source_tokens"].items()},
        "dropped_rules": {k: v[:60] for k, v in report["dropped_rules"].items()}}}
    (MED / "MED_REPORT.json").write_text(json.dumps(full, indent=1, sort_keys=True) + "\n", encoding="utf-8")
    print(json.dumps(summary, indent=1))


if __name__ == "__main__":
    sys.exit(main())
