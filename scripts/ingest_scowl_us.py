#!/usr/bin/env python3
"""Build datasets/en-US/ingest/unigram_scowl_us60_supplement.txt.

Why: the SymSpell 82k list (Google counts intersected with SCOWL) misses many American
spellings and common inflections, so the engine "corrected" valid US words, for example
favorite -> favourite, labor -> labour, theater -> theatre, practicing -> practising.
An audit that ran every SCOWL en_US word through the engine found 5,736 such words at
SCOWL size 60 (the size of the standard en_US spell-checker dictionary).

This adds every lowercase SCOWL en_US word of size <= 60 that is 4+ letters long and not
already in the SymSpell list. Short words are left out on purpose: short typos of common
words (thw, hsa, otu) are where most real fixes happen, and none of the short SCOWL words
were being changed anyway.

Two kinds of row:
- Fix targets (a real count): words with a British spelling in the list borrow its count
  (favorite gets favourite's count); common words (American-only spellings of SCOWL size
  <= 35, any spelling of size <= 20) get a low count taken from the list's own words of the
  same SCOWL size (10th percentile), so they never outrank common words.
- Protect-only (count 0): every other word. It is a valid word that is never changed, but it
  is never offered as a fix either, so rare words (assignations, guvnor, reprehend) do not
  capture typos of common ones (assisnations, guvenor, repremend). Measured on the
  real-typo list: with all words as targets 27 typos went from missed to wrong.

Input: the SCOWL 2020.12.07 release tarball (one explicit download, checked by sha256):
  https://downloads.sourceforge.net/project/wordlist/SCOWL/2020.12.07/scowl-2020.12.07.tar.gz
Licence: SCOWL's MIT-like licence; its notice is already in LICENSES/data/SCOWL_Copyright.txt.

Usage: python3 scripts/ingest_scowl_us.py path/to/scowl-2020.12.07.tar.gz
"""
import hashlib
import re
import sys
import tarfile
from pathlib import Path

SHA256 = "5587667caa20c4891390c2d42dbb4d5c4c3f41bee77af1457ece3ba23fb859cc"
SIZES = (10, 20, 35, 40, 50, 55, 60)
ROOT = Path(__file__).resolve().parent.parent
BASE = ROOT / "datasets/en-US/ingest/unigram_symspell_en_82k.txt"
OUT = ROOT / "datasets/en-US/ingest/unigram_scowl_us60_supplement.txt"


def british_forms(w: str):
    """Likely British spellings of an American word (for borrowing a frequency)."""
    out = set()
    subs = [("or", "our"), ("er", "re"), ("ize", "ise"), ("yze", "yse"), ("ization", "isation"),
            ("og", "ogue"), ("ense", "ence"), ("eling", "elling"), ("eled", "elled"),
            ("eler", "eller"), ("aling", "alling"), ("aled", "alled"), ("ening", "enning")]
    for a, b in subs:
        i = w.find(a)
        while i != -1:
            out.add(w[:i] + b + w[i + len(a):])
            i = w.find(a, i + 1)
    for a, b in [("ors", "ours"), ("ored", "oured"), ("oring", "ouring"), ("orable", "ourable"),
                 ("ers", "res"), ("ter", "tre"), ("ters", "tres"), ("ifact", "efact"),
                 ("eling", "elling"), ("ing", "ling"), ("ed", "led"), ("er", "ler")]:
        if w.endswith(a):
            out.add(w[: -len(a)] + b)
    if w.startswith("sk"):
        out.add("sc" + w[2:])
    out.add(w.replace("aluminum", "aluminium"))
    out.discard(w)
    return out


def main():
    tar_path = Path(sys.argv[1])
    digest = hashlib.sha256(tar_path.read_bytes()).hexdigest()
    if digest != SHA256:
        sys.exit(f"sha256 mismatch: {digest}")
    level = {}  # word -> (smallest SCOWL size, american-only?)
    with tarfile.open(tar_path) as tf:
        for m in tf.getmembers():
            name = Path(m.name).name
            mt = re.fullmatch(r"(english|american)-words\.(\d+)", name)
            if not mt or int(mt.group(2)) not in SIZES:
                continue
            size, us_only = int(mt.group(2)), mt.group(1) == "american"
            for line in tf.extractfile(m).read().decode("latin-1").splitlines():
                if re.fullmatch(r"[a-z]{4,}", line):
                    prev = level.get(line)
                    if prev is None or size < prev[0]:
                        level[line] = (size, us_only)
    base = {}
    with open(BASE, encoding="utf-8-sig") as fh:
        for line in fh:
            p = line.split()
            if len(p) >= 2 and p[1].isdigit():
                base[p[0].lower()] = int(p[1])
    # 10th-percentile count of the list's own words at each SCOWL size
    by_size = {}
    for w, (size, _) in level.items():
        if w in base:
            by_size.setdefault(size, []).append(base[w])
    low_count = {k: sorted(v)[len(v) // 10] for k, v in by_size.items()}
    rows, borrowed, common, protect = [], 0, 0, 0
    for w in sorted(level.keys() - base.keys()):
        size, us_only = level[w]
        cnt = max((base[b] for b in british_forms(w) if b in base), default=0)
        if cnt:
            borrowed += 1
        elif (us_only and size <= 35) or size <= 20:
            cnt = low_count[size]
            common += 1
        else:
            protect += 1
        rows.append(f"{w} {cnt}")
    header = ("# SCOWL en_US size<=60 words (4+ letters) missing from the SymSpell list. "
              "Generated by scripts/ingest_scowl_us.py from scowl-2020.12.07 "
              f"(sha256 {SHA256[:16]}...). SCOWL licence: LICENSES/data/SCOWL_Copyright.txt. "
              "Count 0 = valid word, never offered as a fix.\n")
    OUT.write_text(header + "\n".join(rows) + "\n", encoding="utf-8")
    print(f"wrote {len(rows)} words to {OUT}: {borrowed} with a British variant's count, "
          f"{common} common words at a low count, {protect} protect-only (count 0)")


if __name__ == "__main__":
    main()
