#!/usr/bin/env python3
"""Fetches and compiles Wikipedia's community typo lists into the optional, decoupled `en-US-msp` data pack.

Sources (CC BY-SA 4.0, (c) Wikipedia contributors):
  RETF  https://en.wikipedia.org/w/index.php?title=Wikipedia:AutoWikiBrowser/Typos&action=raw
        rules: <Typo word="..." find="REGEX" replace="TEMPLATE" />   (.NET/JS regex dialect, case-sensitive, $1 backrefs)
  FLAT  https://en.wikipedia.org/w/index.php?title=Wikipedia:Lists_of_common_misspellings/For_machines&action=raw
        entries: typo->correction[, correction2 ...]

Subcommands
  fetch   one explicit, polite network step (the app itself never does this): resolves each page's latest revision id,
          downloads exactly that revision (so the build is reproducible), records url/revid/timestamp/sha256/fetch time.
  build   compiles whatever inputs are given into
            <out>/en-US-msp.acpack                       the runtime data pack (CC BY-SA 4.0)
            <out>/en-US-msp/en-US-msp.tsv                every shipped rule as plain text (schema: README_DATA.md)
            <out>/en-US-msp/skipped_rules.tsv            every rejected rule + reason (transparency / reuse)
            <out>/en-US-msp/MANIFEST.json, ATTRIBUTION.md, README_DATA.md

Design (why there is no regex engine at runtime)
  RETF rules are expanded at BUILD time into static word -> word pairs that the existing rule lookup (prefix-bucketed shards) serves in O(1).
  The RETF regex is NEVER executed here either: a strict recursive parser accepts only a finite subset (literals, escaped punctuation, [classes],
  (groups|alternation), (?:...), `?`, and `\\b` at the very start/end). Everything else (`* + {m,n} . ^ $ \\w \\s`, lookaround, flags, spaces)
  is rejected, so catastrophic backtracking and unbounded expansion are impossible by construction; a hard variant cap bounds the work.
  Boundary handling: `\\b...\\b` -> whole-word pair; a single boundary -> prefix/suffix rule expanded ONLY over real vocabulary words
  (category community_uncertain); no boundary (substring rule) -> rejected.
  Tiering: whole-word literal rules whose typo has >= --auto-min-len letters and the FLAT list are `community_misspelling` (silent auto-correct);
  short typos and vocabulary-derived forms are `community_uncertain` (engine fires them only at Aggressive level).
  Gates for every pair: single lowercase word, typo is NOT a valid vocabulary word, correction IS a valid word, no clash with core rules,
  rules naming the same typo with different corrections are dropped, wiki markup / `_`-prefixed / multi-word / context rules rejected.
"""
import argparse
import bisect
import hashlib
import html
import json
import re
import sys
import time
import urllib.parse
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(Path(__file__).resolve().parent))

RETF_TITLE = "Wikipedia:AutoWikiBrowser/Typos"
FLAT_TITLE = "Wikipedia:Lists_of_common_misspellings/For_machines"
LEGAL_URL = "https://creativecommons.org/licenses/by-sa/4.0/legalcode.txt"
LICENSE_URL = "https://creativecommons.org/licenses/by-sa/4.0/"
API = "https://en.wikipedia.org/w/api.php"
UA = "WinAutoCorrect-data-build/1.0 (open-source offline autocorrect; one-off dictionary build; see project repository)"

MAX_INPUT_BYTES = 20 * 1024 * 1024
MAX_RULES = 200_000
MAX_PATTERN_LEN = 300
MAX_VARIANTS = 256          # hard cap on expansions of ONE rule
MAX_CLASS = 40
MAX_DEPTH = 8
DERIVED_PER_VARIANT = 40    # vocab-derived typos per prefix/suffix variant
WORD_RE = re.compile(r"^[a-z]+(?:'[a-z]+)*$")
WIKI_MARKERS = ("[[", "]]", "{{", "}}", "<", ">", "http", "\\[", "\\]", "\\{", "\\}", "''")


class Unsupported(Exception):
    pass


# ----------------------------------------------------------------------------------------------------------------------
# fetch
# ----------------------------------------------------------------------------------------------------------------------
def _get(url, limit=MAX_INPUT_BYTES):
    req = urllib.request.Request(url, headers={"User-Agent": UA})
    with urllib.request.urlopen(req, timeout=60) as r:
        data = r.read(limit + 1)
    if len(data) > limit:
        raise SystemExit(f"refusing response larger than {limit} bytes: {url}")
    return data


def fetch_page(title, out_dir, name):
    q = urllib.parse.urlencode({"action": "query", "prop": "revisions", "rvprop": "ids|timestamp", "rvslots": "main",
                                "titles": title.replace("_", " "), "format": "json", "formatversion": "2"})
    meta = json.loads(_get(f"{API}?{q}").decode("utf-8"))
    rev = meta["query"]["pages"][0]["revisions"][0]
    revid, ts = rev["revid"], rev["timestamp"]
    raw_url = "https://en.wikipedia.org/w/index.php?" + urllib.parse.urlencode({"title": title, "oldid": revid, "action": "raw"})
    data = _get(raw_url)
    path = out_dir / f"{name}.txt"
    path.write_bytes(data)
    return {"name": name, "title": title.replace("_", " "), "page_url": f"https://en.wikipedia.org/wiki/{title}",
            "history_url": f"https://en.wikipedia.org/w/index.php?title={title}&action=history",
            "fetched_url": raw_url, "revision_id": revid, "revision_timestamp": ts, "bytes": len(data),
            "sha256": hashlib.sha256(data).hexdigest(), "file": path.name}


def cmd_fetch(a):
    out = Path(a.out_dir)
    out.mkdir(parents=True, exist_ok=True)
    manifest = {"fetched_at_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()), "sources": []}
    for title, name in ((RETF_TITLE, "retf"), (FLAT_TITLE, "flat")):
        manifest["sources"].append(fetch_page(title, out, name))
        time.sleep(1.0)  # be polite to the servers
    (out / "LICENSE-CC-BY-SA-4.0.txt").write_bytes(_get(LEGAL_URL))
    manifest["license_text"] = {"url": LEGAL_URL, "file": "LICENSE-CC-BY-SA-4.0.txt"}
    (out / "fetch_manifest.json").write_text(json.dumps(manifest, indent=1), encoding="utf-8")
    print(json.dumps(manifest, indent=1))
    return 0


# ----------------------------------------------------------------------------------------------------------------------
# strict regex-subset parser / enumerator (nothing is ever executed as a regex)
# ----------------------------------------------------------------------------------------------------------------------
class Parser:
    def __init__(self, pat):
        self.p = pat
        self.i = 0
        self.ngroups = 0

    def parse(self):
        alts = self.alts(0)
        if self.i != len(self.p):
            raise Unsupported("unbalanced_parenthesis")
        return alts

    def alts(self, depth):
        if depth > MAX_DEPTH:
            raise Unsupported("nesting_too_deep")
        out = [self.seq(depth)]
        while self.i < len(self.p) and self.p[self.i] == "|":
            self.i += 1
            out.append(self.seq(depth))
        return out

    def seq(self, depth):
        nodes = []
        while self.i < len(self.p) and self.p[self.i] not in "|)":
            node = self.atom(depth)
            if self.i < len(self.p) and self.p[self.i] == "?":
                self.i += 1
                if self.i < len(self.p) and self.p[self.i] in "?+*":
                    raise Unsupported("lazy_or_possessive_quantifier")
                node = ("opt", node)
            nodes.append(node)
        return nodes

    def atom(self, depth):
        c = self.p[self.i]
        if c == "\\":
            if self.i + 1 >= len(self.p):
                raise Unsupported("dangling_backslash")
            n = self.p[self.i + 1]
            if n.isalnum() or n == "_":
                raise Unsupported("escape_class_or_boundary:\\" + n)  # \b mid-pattern, \w, \s, \d, \1 ...
            if n in "\\":
                raise Unsupported("escaped_backslash")
            self.i += 2
            return ("lit", n)
        if c == "[":
            return self.char_class()
        if c == "(":
            self.i += 1
            capturing = True
            if self.p.startswith("?", self.i):
                if self.p.startswith("?:", self.i):
                    self.i += 2
                    capturing = False
                else:
                    raise Unsupported("lookaround_or_extended_group")
            idx = None
            if capturing:
                self.ngroups += 1
                idx = self.ngroups
            alts = self.alts(depth + 1)
            if self.i >= len(self.p) or self.p[self.i] != ")":
                raise Unsupported("unbalanced_parenthesis")
            self.i += 1
            return ("group", idx, alts)
        if c in "*+{}.^$":
            raise Unsupported("unsupported_operator:" + c)
        if c in " \t\r\n":
            raise Unsupported("multiword_or_whitespace")
        if c == "?":
            raise Unsupported("dangling_quantifier")
        self.i += 1
        return ("lit", c)

    def char_class(self):
        self.i += 1
        if self.i < len(self.p) and self.p[self.i] == "^":
            raise Unsupported("negated_class")
        chars = []
        while True:
            if self.i >= len(self.p):
                raise Unsupported("unterminated_class")
            c = self.p[self.i]
            if c == "]" and chars:
                self.i += 1
                break
            if c == "\\":
                if self.i + 1 >= len(self.p) or self.p[self.i + 1].isalnum():
                    raise Unsupported("escape_in_class")
                chars.append(self.p[self.i + 1])
                self.i += 2
            elif self.i + 2 < len(self.p) and self.p[self.i + 1] == "-" and self.p[self.i + 2] != "]":
                lo, hi = c, self.p[self.i + 2]
                if not (lo.isalnum() and hi.isalnum() and lo <= hi and ord(hi) - ord(lo) < MAX_CLASS):
                    raise Unsupported("bad_range")
                chars.extend(chr(x) for x in range(ord(lo), ord(hi) + 1))
                self.i += 3
            else:
                chars.append(c)
                self.i += 1
            if len(chars) > MAX_CLASS:
                raise Unsupported("class_too_large")
        return ("class", sorted(set(chars)))


def enum_seq(seq):
    results = [("", {})]
    for node in seq:
        opts = enum_node(node)
        nxt = []
        for s, c in results:
            for s2, c2 in opts:
                d = dict(c)
                d.update(c2)
                nxt.append((s + s2, d))
                if len(nxt) > MAX_VARIANTS:
                    raise Unsupported("too_many_variants")
        results = nxt
    return results


def enum_node(node):
    k = node[0]
    if k == "lit":
        return [(node[1], {})]
    if k == "class":
        return [(ch, {}) for ch in node[1]]
    if k == "opt":
        return enum_node(node[1]) + [("", {})]
    out = []
    for alt in node[2]:
        for s, c in enum_seq(alt):
            caps = dict(c)
            if node[1] is not None:
                caps[node[1]] = s
            out.append((s, caps))
            if len(out) > MAX_VARIANTS:
                raise Unsupported("too_many_variants")
    return out


def enumerate_find(find):
    """-> (lead_boundary, trail_boundary, [(matched, captures)], ngroups)"""
    if len(find) > MAX_PATTERN_LEN:
        raise Unsupported("pattern_too_long")
    lead = find.startswith("\\b")
    if lead:
        find = find[2:]
    trail = find.endswith("\\b") and not find.endswith("\\\\b")
    if trail:
        find = find[:-2]
    if not find:
        raise Unsupported("empty_pattern")
    parser = Parser(find)
    ast = parser.parse()
    variants = []
    for alt in ast:
        variants.extend(enum_seq(alt))
        if len(variants) > MAX_VARIANTS:
            raise Unsupported("too_many_variants")
    return lead, trail, variants, parser.ngroups


def parse_template(rep, ngroups):
    toks, i = [], 0
    while i < len(rep):
        c = rep[i]
        if c == "$":
            if i + 1 < len(rep) and rep[i + 1] in "123456789":
                n = int(rep[i + 1])
                if n > ngroups:
                    raise Unsupported("bad_backref")
                toks.append(n)
                i += 2
                continue
            raise Unsupported("unsupported_replacement_syntax")
        if c == "\\":
            raise Unsupported("unsupported_replacement_syntax")
        toks.append(c)
        i += 1
    return toks


def apply_template(toks, caps):
    return "".join(caps.get(t, "") if isinstance(t, int) else t for t in toks)


def norm_case(m, r):
    """RETF is case-sensitive; our runtime is case-preserving. Accept lower/Capitalised typo forms only."""
    if m == m.lower():
        return (m, r) if r == r.lower() else None
    if m[0].isupper() and m[1:] == m[1:].lower():
        return (m.lower(), r.lower()) if r[:1].isupper() and r[1:] == r[1:].lower() else None
    return None


# ----------------------------------------------------------------------------------------------------------------------
# RETF compile
# ----------------------------------------------------------------------------------------------------------------------
TYPO_RE = re.compile(r"<Typo\b([^>]*?)/>", re.S)
ATTR_RE = re.compile(r'(\w+)\s*=\s*"([^"]*)"')
COMMENT_RE = re.compile(r"<!--.*?-->", re.S)


def parse_retf(text):
    text = COMMENT_RE.sub("", text)
    rules = []
    for m in TYPO_RE.finditer(text):
        attrs = {k: html.unescape(v) for k, v in ATTR_RE.findall(m.group(1))}
        rules.append(attrs)
        if len(rules) > MAX_RULES:
            raise SystemExit("RETF input has too many rules")
    return rules


class Vocab:
    def __init__(self, words):
        self.set = set(words)
        self.fwd = sorted(self.set)
        self.rev = sorted(w[::-1] for w in self.set)

    def with_prefix(self, pre):
        i = bisect.bisect_left(self.fwd, pre)
        out = []
        while i < len(self.fwd) and self.fwd[i].startswith(pre):
            out.append(self.fwd[i])
            i += 1
        return out

    def with_suffix(self, suf):
        key = suf[::-1]
        i = bisect.bisect_left(self.rev, key)
        out = []
        while i < len(self.rev) and self.rev[i].startswith(key):
            out.append(self.rev[i][::-1])
            i += 1
        return out


def compile_retf(rules, vocab, auto_min_len):
    """-> (pairs: list[(typo, correction, tier, rule_word)], skipped: list[(reason, word, find)])"""
    pairs, skipped = [], []
    for r in rules:
        word, find, rep = r.get("word", ""), r.get("find"), r.get("replace")

        def skip(reason):
            skipped.append((reason, word, (find or "")[:200]))

        if find is None or rep is None:
            skip("malformed_rule")
            continue
        if word.startswith("_"):
            skip("private_underscore_rule")
            continue
        if any(mk in find.replace("(?<", "(?") or mk in rep for mk in WIKI_MARKERS):  # '(?<' is regex lookbehind, not markup
            skip("wiki_markup")
            continue
        try:
            lead, trail, variants, ng = enumerate_find(find)
            toks = parse_template(rep, ng)
        except Unsupported as e:
            reason = str(e)
            skip("multiword_or_context_rule" if reason in ("multiword_or_whitespace", "lookaround_or_extended_group") else "unsupported_syntax:" + reason)
            continue
        if not (lead or trail):
            skip("substring_rule_no_word_boundary")
            continue
        got = 0
        for matched, caps in variants:
            replacement = apply_template(toks, caps)
            pair = norm_case(matched, replacement)
            if pair is None:
                skip("case_sensitive_rule")
                continue
            m, rr = pair
            if lead and trail:
                tier = "community_misspelling" if len(m) >= auto_min_len else "community_uncertain"
                cand = [(m, rr, tier)]
            else:
                if len(m) < 4 or len(rr) < 3:
                    skip("affix_rule_too_short")
                    continue
                cand = []
                if lead:   # typo prefix m replaced by rr; the rest of the word is unchanged
                    for w in vocab.with_prefix(rr)[:DERIVED_PER_VARIANT * 4]:
                        if w != rr:
                            cand.append((m + w[len(rr):], w, "community_uncertain"))
                else:      # trail only: typo suffix
                    for w in vocab.with_suffix(rr)[:DERIVED_PER_VARIANT * 4]:
                        if w != rr:
                            cand.append((w[: len(w) - len(rr)] + m, w, "community_uncertain"))
                cand = cand[:DERIVED_PER_VARIANT]
                if not cand:
                    skip("affix_rule_no_vocabulary_match")
                    continue
            for t, c, tier in cand:
                if not WORD_RE.match(t) or not WORD_RE.match(c) or len(t) < 2 or len(t) > 40 or len(c) > 40:
                    skip("not_a_single_word")
                elif t == c:
                    skip("identical")
                elif t in vocab.set:
                    skip("typo_is_valid_word")
                elif c not in vocab.set:
                    skip("target_not_valid_word")
                else:
                    pairs.append((t, c, tier, word))
                    got += 1
    return pairs, skipped


def load_core_rule_sources():
    out = {}
    sj = ROOT / "datasets/en-US/source.json"
    if sj.exists():
        for r in json.loads(sj.read_text(encoding="utf-8")).get("rules", []):
            out[r["source"]] = r["replacement"]
    rc = ROOT / "datasets/en-US/ingest/rules_curated.txt"
    if rc.exists():
        for line in rc.read_text(encoding="utf-8").splitlines():
            if line.startswith("#"):
                continue
            for tok in line.split():
                if ">" in tok:
                    a, b = tok.split(">", 1)
                    out.setdefault(a.lower(), b.lower())
    return out


def merge(retf_pairs, flat_rules, core):
    """Resolve duplicates/conflicts. FLAT (human-curated for machines) wins when it agrees; disagreement drops the typo."""
    best, skipped = {}, []
    conflicts = set()

    def offer(t, c, tier, origin, rule_word):
        if t in conflicts:
            return
        if t in core:
            skipped.append(("already_in_core_rules" if core[t] == c else "conflicts_with_core_rule", rule_word, f"{t}->{c}"))
            return
        if t in best and best[t][0] != c:
            conflicts.add(t)
            skipped.append(("conflict_between_rules", rule_word, f"{t}->{c} vs {best[t][0]}"))
            del best[t]
            return
        if t in best:
            # same correction: keep the more conservative tier only if FLAT confirms it
            if origin == "FLAT":
                best[t] = (c, "community_misspelling", "FLAT+" + best[t][2], rule_word)
            return
        best[t] = (c, tier, origin, rule_word)

    for t, c, tier, w in retf_pairs:
        offer(t, c, tier, "RETF", w)
    for r in flat_rules:
        offer(r["source"], r["replacement"], "community_misspelling", "FLAT", "flat-list")
    return best, skipped


# ----------------------------------------------------------------------------------------------------------------------
# build
# ----------------------------------------------------------------------------------------------------------------------
def sha256_file(p):
    return hashlib.sha256(Path(p).read_bytes()).hexdigest()


def source_info(path, manifest, name, revision_arg):
    info = {"name": name, "file": Path(path).name, "sha256": sha256_file(path), "bytes": Path(path).stat().st_size}
    if manifest:
        for s in manifest["sources"]:
            if s["name"] == name:
                info.update({k: s[k] for k in ("title", "page_url", "history_url", "fetched_url", "revision_id", "revision_timestamp")})
                info["fetched_at_utc"] = manifest["fetched_at_utc"]
                info["provenance"] = "recorded by `wikipedia_typos.py fetch`"
                return info
    info["revision_id"] = revision_arg or "unknown"
    info["provenance"] = "supplied by the operator; not fetched by this tool (unverified)"
    info["page_url"] = "https://en.wikipedia.org/wiki/" + (RETF_TITLE if name == "retf" else FLAT_TITLE)
    info["history_url"] = f"https://en.wikipedia.org/w/index.php?title={RETF_TITLE if name == 'retf' else FLAT_TITLE}&action=history"
    info["title"] = (RETF_TITLE if name == "retf" else FLAT_TITLE).replace("_", " ")
    return info


README_DATA = """# en-US-msp data files (schema)

Wikipedia community typo data compiled for WinAutoCorrect. Licence: **CC BY-SA 4.0**, (c) Wikipedia contributors.
Nothing here is code; any program may read these files.

## en-US-msp.tsv  (UTF-8, tab separated, `#` lines are comments)
| column | meaning |
|---|---|
| typo | lowercase single word that is not in the English vocabulary |
| correction | lowercase valid English word (letters and inner apostrophes) |
| tier | `auto` = silent auto-correct (pack category `community_misspelling`); `uncertain` = only at Aggressive level (`community_uncertain`) |
| origin | `RETF`, `FLAT`, or `FLAT+RETF` (both lists agree) |
| rule | RETF `word` attribute (or `flat-list`) the pair was derived from |

## skipped_rules.tsv
`reason<TAB>rule<TAB>detail` for every rejected rule or pair (wiki markup, context/multi-word, unsupported regex syntax, typo is a valid word, ...).

## en-US-msp.acpack
The same rules in WinAutoCorrect's compressed container (format v3, see docs/ARCHITECTURE.md); rules are JSON inside zlib shards.

## MANIFEST.json
Sources (page URL, exact revision id, timestamp, sha256), build parameters, filter statistics, output hashes.
Rebuild: `python scripts/wikipedia_typos.py fetch` then `python scripts/wikipedia_typos.py build ...`.
"""


def attribution(manifest_sources, stats):
    lines = ["# Attribution and licence - en-US-msp data pack", "",
             "This data pack is derived from pages of English Wikipedia written by **Wikipedia contributors** and is licensed under the",
             f"**Creative Commons Attribution-ShareAlike 4.0 International licence (CC BY-SA 4.0)**: {LICENSE_URL}",
             "The full legal text is in `LICENSE-CC-BY-SA-4.0.txt` when it was fetched with the data (see `fetch`), otherwise at " + LEGAL_URL + ".", "",
             "You may copy, redistribute and adapt this data, including commercially, provided you give attribution, indicate changes, and license your adaptations of the",
             "data under CC BY-SA 4.0 as well. The WinAutoCorrect program itself is separate software under MIT OR Apache-2.0: it only reads this data file at run time and",
             "contains none of this data in its source code.", "", "## Sources"]
    for s in manifest_sources:
        lines += [f"- **{s['title']}** - {s['page_url']}", f"  - authors: see the page history {s['history_url']}",
                  f"  - revision id: {s['revision_id']}" + (f" ({s['revision_timestamp']})" if s.get('revision_timestamp') else ""),
                  f"  - fetched: {s.get('fetched_at_utc', 'unknown')} ; file `{s['file']}` sha256 {s['sha256']} ; provenance: {s['provenance']}"]
    names = {x["name"] for x in manifest_sources}
    lines += ["", "## Changes made (compilation and filtering)"]
    if "retf" in names:
        lines += ["- RETF regular-expression rules were expanded at build time into explicit word pairs using a restricted, non-executing parser; unsupported or context-dependent rules were dropped.",
                  "- RETF rules rejected: wiki markup, multi-word or context rules, `_`-prefixed rules, substring rules without word boundaries, case-sensitive proper-noun style rules."]
    if "flat" in names:
        lines += ["- Flat-list entries with several alternative corrections were dropped, as were entries that are not a plain word, whose typo is a valid English word, or whose correction is not a valid word."]
    lines += ["- Pairs kept only when the typo is not a valid English word, the correction is, and neither contradicts the core dictionary; conflicting rules were dropped.",
              "- Entries were lower-cased and tagged `auto` (silent) or `uncertain` (Aggressive level only).",
              "- Build statistics: " + json.dumps(stats, sort_keys=True), ""]
    return "\n".join(lines)


def cmd_build(a):
    if not (a.retf or a.flat):
        raise SystemExit("give --retf and/or --flat")
    vocab = Vocab({l.lstrip("\ufeff").split()[0] for l in Path(a.vocab).read_text(encoding="utf-8-sig").splitlines() if l.strip()})
    manifest = json.loads(Path(a.manifest).read_text(encoding="utf-8")) if a.manifest and Path(a.manifest).exists() else None
    sources, retf_pairs, skipped, flat_rules, stats = [], [], [], [], {}
    if a.retf:
        if Path(a.retf).stat().st_size > MAX_INPUT_BYTES:
            raise SystemExit("RETF file too large")
        rules = parse_retf(Path(a.retf).read_text(encoding="utf-8"))
        retf_pairs, sk = compile_retf(rules, vocab, a.auto_min_len)
        skipped += sk
        stats["retf_rules_read"] = len(rules)
        stats["retf_pairs_candidate"] = len(retf_pairs)
        sources.append(source_info(a.retf, manifest, "retf", a.retf_revision))
    if a.flat:
        import ingest_wikipedia_misspellings as flat
        flat_rules, fstats = flat.parse(Path(a.flat).read_text(encoding="utf-8").splitlines(), vocab.set)
        stats["flat"] = fstats
        sources.append(source_info(a.flat, manifest, "flat", a.flat_revision))
    core = load_core_rule_sources()
    best, sk = merge(retf_pairs, flat_rules, core)
    skipped += sk
    reasons = {}
    for reason, *_ in skipped:
        reasons[reason.split(":")[0]] = reasons.get(reason.split(":")[0], 0) + 1
    stats["skipped_by_reason"] = dict(sorted(reasons.items(), key=lambda kv: -kv[1]))
    stats["rules_shipped"] = len(best)
    stats["rules_auto"] = sum(1 for v in best.values() if v[1] == "community_misspelling")
    stats["rules_uncertain"] = len(best) - stats["rules_auto"]

    rules_json = []
    for t in sorted(best):
        c, tier, origin, w = best[t]
        prov = f"Wikipedia community typo data ({origin}), CC BY-SA 4.0 - see ATTRIBUTION.md" + (f"; RETF rule {w}" if origin.endswith("RETF") else "")
        rules_json.append({"id": f"en-US-msp:{t}", "source": t, "replacement": c, "case_mode": "case_preserving", "enabled": True,
                           "priority": 0, "category": tier, "provenance": prov})
    src_dir = ROOT / "datasets_optional/en-US-msp"
    src_dir.mkdir(parents=True, exist_ok=True)
    meta = {"language_code": "en-US-msp", "display_name": "English community typo data (Wikipedia, CC BY-SA)", "pack_version": "2",
            "license": "CC-BY-SA-4.0",
            "sources": [f"{s['title']} ({s['page_url']}), revision {s['revision_id']}, CC BY-SA 4.0, (c) Wikipedia contributors - see ATTRIBUTION.md" for s in sources]}
    (src_dir / "source.json").write_text(json.dumps({"metadata": meta, "vocab": [], "rules": rules_json, "bigrams": [], "homograph_guards": []}, indent=1), encoding="utf-8")

    out = Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    import build_dictpacks as b
    pack = out / "en-US-msp.acpack"
    b.build_acpack(src_dir / "source.json", pack)
    ex = out / "en-US-msp"
    ex.mkdir(exist_ok=True)
    with open(ex / "en-US-msp.tsv", "w", encoding="utf-8", newline="\n") as fh:
        fh.write("# en-US-msp: Wikipedia community typo data, CC BY-SA 4.0 (c) Wikipedia contributors. Schema: README_DATA.md\n# typo\tcorrection\ttier\torigin\trule\n")
        for t in sorted(best):
            c, tier, origin, w = best[t]
            fh.write(f"{t}\t{c}\t{'auto' if tier == 'community_misspelling' else 'uncertain'}\t{origin}\t{w}\n")
    with open(ex / "skipped_rules.tsv", "w", encoding="utf-8", newline="\n") as fh:
        fh.write("# reason\trule\tdetail\n")
        for reason, w, d in sorted(skipped):
            fh.write(f"{reason}\t{w}\t{d.replace(chr(9), ' ')}\n")
    (ex / "README_DATA.md").write_text(README_DATA, encoding="utf-8")
    (ex / "ATTRIBUTION.md").write_text(attribution(sources, stats), encoding="utf-8")
    lic = Path(a.manifest).parent / "LICENSE-CC-BY-SA-4.0.txt" if a.manifest else None
    if lic and lic.exists():
        (ex / "LICENSE-CC-BY-SA-4.0.txt").write_bytes(lic.read_bytes())
    (ex / "MANIFEST.json").write_text(json.dumps({
        "schema": 1, "license": "CC-BY-SA-4.0", "license_url": LICENSE_URL, "sources": sources,
        "build": {"tool": "scripts/wikipedia_typos.py", "auto_min_len": a.auto_min_len, "max_variants_per_rule": MAX_VARIANTS,
                  "vocabulary": str(a.vocab), "vocabulary_sha256": sha256_file(a.vocab), "built_at_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())},
        "stats": stats,
        "outputs": {"en-US-msp.acpack": sha256_file(pack), "en-US-msp.tsv": sha256_file(ex / "en-US-msp.tsv"), "skipped_rules.tsv": sha256_file(ex / "skipped_rules.tsv")},
    }, indent=1), encoding="utf-8")
    print(json.dumps(stats, indent=1))
    return 0


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    f = sub.add_parser("fetch", help="download exact revisions of both pages (network)")
    f.add_argument("--out-dir", default=str(ROOT / "datasets_optional/en-US-msp/raw"))
    b = sub.add_parser("build", help="compile inputs into the pack and the plain-text data files")
    b.add_argument("--retf", type=Path)
    b.add_argument("--flat", type=Path)
    b.add_argument("--manifest", type=Path, help="fetch_manifest.json written by `fetch`")
    b.add_argument("--retf-revision", help="revision id if --manifest is not used (recorded as unverified)")
    b.add_argument("--flat-revision")
    b.add_argument("--vocab", type=Path, default=ROOT / "datasets/en-US/ingest/unigram_symspell_en_82k.txt")
    b.add_argument("--out", type=Path, default=ROOT / "Dictionaries/Optional")
    b.add_argument("--auto-min-len", type=int, default=5, help="whole-word RETF typos shorter than this are 'uncertain' (Aggressive only)")
    a = ap.parse_args(argv)
    return cmd_fetch(a) if a.cmd == "fetch" else cmd_build(a)


if __name__ == "__main__":
    sys.exit(main())
