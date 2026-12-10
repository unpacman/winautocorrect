#!/usr/bin/env python3
"""NOTE: superseded as the pack builder by scripts/wikipedia_typos.py (which imports `parse` from this module for the flat list).
OPTIONAL community pack from Wikipedia's "Lists of common misspellings/For machines".

LICENCE WARNING: that list is CC BY-SA. This script therefore NEVER touches the default build: it reads the
page text you saved locally (--input) and writes a SEPARATE optional pack to dist/optional/en-US-msp.acpack
(`optional_community: true` when published; licence CC-BY-SA-4.0; off by default). Do not copy the output into
Dictionaries/Languages/ unless the project owner has decided to ship a share-alike optional pack.

Input format (one per line):  misspelling->correction   (lines with several corrections are skipped: ambiguous).
Gates: single plain words only; the misspelling must NOT be a valid English word; the correction MUST be one.
"""
import argparse, json, re, sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
WORD = re.compile(r"^[a-z]{2,40}$")


def parse(lines, vocab):
    rules, stats = [], {"kept": 0, "ambiguous": 0, "not_plain": 0, "source_is_valid_word": 0, "target_not_valid": 0}
    seen = set()
    for raw in lines:
        raw = raw.strip()
        if "->" not in raw or raw.startswith(("#", "<", "=")):
            continue
        src, _, rest = raw.partition("->")
        src = src.strip().lower()
        if "," in rest:
            stats["ambiguous"] += 1
            continue
        tgt = rest.strip().lower()
        if not WORD.match(src) or not WORD.match(tgt):
            stats["not_plain"] += 1
            continue
        if src in vocab:
            stats["source_is_valid_word"] += 1
            continue
        if tgt not in vocab:
            stats["target_not_valid"] += 1
            continue
        if src in seen:
            continue
        seen.add(src)
        rules.append({"id": f"en-US-msp:{src}", "source": src, "replacement": tgt, "case_mode": "case_preserving",
                      "enabled": True, "priority": 0, "category": "community_misspelling",
                      "provenance": "Wikipedia:Lists of common misspellings (CC BY-SA)"})
        stats["kept"] += 1
    return rules, stats


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--input", type=Path, required=True)
    ap.add_argument("--revision", required=True, help="page revision id/date you saved (recorded in the pack metadata)")
    ap.add_argument("--vocab", type=Path, default=Path("datasets/en-US/ingest/unigram_symspell_en_82k.txt"))
    ap.add_argument("--out-dir", type=Path, default=Path("dist/optional"))
    a = ap.parse_args(argv)
    vocab = {l.lstrip("\ufeff").split()[0] for l in a.vocab.read_text(encoding="utf-8-sig").splitlines() if l.strip()}
    rules, stats = parse(a.input.read_text(encoding="utf-8").splitlines(), vocab)
    src_dir = Path("datasets_optional/en-US-msp")
    src_dir.mkdir(parents=True, exist_ok=True)
    meta = {"language_code": "en-US-msp", "display_name": "English common misspellings (community, CC BY-SA)",
            "pack_version": "1", "license": "CC-BY-SA-4.0",
            "sources": [f"Wikipedia: Lists of common misspellings/For machines, revision {a.revision}, CC BY-SA 4.0 - attribution to Wikipedia contributors; derivative packs must stay CC BY-SA."]}
    (src_dir / "source.json").write_text(json.dumps({"metadata": meta, "vocab": [], "rules": rules, "bigrams": [], "homograph_guards": []}, indent=1), encoding="utf-8")
    import build_dictpacks as b
    a.out_dir.mkdir(parents=True, exist_ok=True)
    b.build_acpack(src_dir / "source.json", a.out_dir / "en-US-msp.acpack")
    print(json.dumps(stats))
    return 0


if __name__ == "__main__":
    sys.exit(main())
