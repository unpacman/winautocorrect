# Data sources, provenance and licences

Principle: *do not assume a dataset is redistributable because it is public.* Every item below was checked at its primary
source this project's research phase ([`RESEARCH_FINDINGS.md`](RESEARCH_FINDINGS.md) has evidence levels).

## Shipped in the default packs
| Data | Source | Licence / obligation |
|---|---|---|
| English vocabulary (82,853 words) + bigrams (top 120k) | SymSpell `frequency_dictionary_en_82_765.txt`, `frequency_bigramdictionary_en_243_342.txt` (github.com/wolfgarbe/SymSpell) | Code MIT. Per its README the lists are Google Books Ngram (**CC BY 3.0**, attribution) intersected with SCOWL/hunspell word lists. Counts scaled /8 (unigrams) and /64 (bigrams) to fit u32. |
| SCOWL notices | Kevin Atkinson, wordlist.aspell.net | Permissive MIT-like; component notices (Princeton WordNet, Ispell, public-domain lists) must accompany redistribution. Full upstream notice: `LICENSES/data/SCOWL_Copyright.txt`. |
| 756 English rules, apostrophe/contraction rules | original work | MIT OR Apache-2.0 |
| Hinglish lexicon (5,352 spellings), verb paradigms, variants, bigrams | original work (`scripts/gen_hinglish_lexicon.py`) | MIT OR Apache-2.0 |
| Hinglish tiers `hi-Latn` core / `hi-Latn-ext` / optional `hi-Latn-ambig` (see section below) | Aksharantar x IndicCorp v2 (+ Dakshina romanisations, used with its creators' permission), curated by `scripts/curate_hinglish.py` and `scripts/build_hinglish_ext.py` | CC0 / CC-BY per Aksharantar row; Dakshina CC BY-SA 4.0 by permission |

## Hinglish tiers (rc3, all numbers measured in the Linux sandbox with the shipped_packs gate)
Source data: Antigravity's Devanagari->Latin tier tables and Latin variant files (Aksharantar romanisations x IndicCorp v2 Hindi frequency ranks; Devanagari never enters the app).
All 14 delivered packages were opened and their row counts cross-checked against MANIFEST.json (see docs/ANTIGRAVITY_AUDIT.md).
| Pack | Where | Words | Size | Role |
|---|---|---|---|---|
| `hi-Latn` | `Dictionaries/Languages/` (default, mounted) | 29,937 curated corpus words + 5,352 hand-curated | 405 KB | valid words AND correction targets; `scripts/curate_hinglish.py` (freq >= 1000, <= 2 variants, no letter repeated 3+ times, English-proximity guard below freq 50,000) |
| `hi-Latn-ext` | `Dictionaries/Languages/` (default, mounted, lazily read) | 620,194 | 2.57 MB | **protect-only** (header flag): valid words, never a correction target; `scripts/build_hinglish_ext.py` (attested Aksharantar-origin spellings of words with corpus freq >= 10, generated spellings only for freq >= 50, English-proximity filtered) |
| `hi-Latn-ambig` | `Dictionaries/Optional/` (default OFF, opt-in) | about 0.5 M | 1.43 MB | **protect-only**: spellings withheld above because they lie within 2 edits of one of the 30,000 most frequent English words (protecting them costs English typo correction); for heavy Hinglish writers |
English-proximity guard = SymSpell deletion-neighbourhood test (a conservative superset of "within 2 edits; 1 edit for words shorter than 6 letters").
Gate measurements (random typos of real words; right / wrong / untouched):
| Configuration | English (en + hi mounted) | Hinglish |
|---|---|---|
| English pack only | 3099 / 0 / 848 | - |
| rc2 35 KB hi-Latn | 3093 / 0 / 854 | 1578 / 1 / 1164 |
| unguarded core (freq >= 1000, 172k words) | 2904 / 0 / 1043 | 1142 / 1 / 1600 |
| **shipped: guarded core (guard < 50,000)** | **3048 / 0 / 899** | **1306 / 1 / 1436** |
| shipped core + ext mounted | 3048 / 0 / 899 | 1293 / 1 / 1449 |
| guard on all words | 3093 / 0 / 854 | 1424 / 1 / 1318 |
| all 1.07 M pkg_01 words merged into one pack (as delivered) | not measured | 772 / 20 / 1951 |
Correction (honest note): the rc3 first report said English was "unchanged" - that was true only with the English pack mounted alone. With both default packs mounted the unguarded core cost 195 English corrections; the guard recovers most of that. The remaining -51 (-1.3 points) is the price of protecting 5.5k common Hinglish words that look like English typos (invariant 1: protecting valid words outranks aggressiveness).
"Right" also falls as the lexicon grows because more of the gate's typo strings become valid attested spellings (the gate's typos derive from the small curated list).
Words below the cut are not discarded: they stay in the archived tier files; spellings withheld by the guard are shipped in the opt-in `hi-Latn-ambig` pack.
Dakshina-derived data: see `LICENSES/data/Dakshina_PERMISSION.md`.

## Pack format v3 (rc3)
ACPK1 version 3 keeps v2 sharding (length x first letter) and replaces the JSON shard payloads of vocabulary and bigrams with compact binary: front-coded sorted words
(shared-prefix byte, suffix, no JSON) plus a 1-byte frequency (counts 1-16 exact, above that logarithmic with relative error <= 5 %; re-encoding is idempotent so updates never drift). Rules and homograph guards stay JSON (small).
Header flag byte (offset 11) bit 0 = protect-only. v1/v2 packs remain readable (fixture `crates/ac-dictpack/tests/fixtures/legacy_v2_hi-Latn.acpack`). Decoders validate counts,
lengths, UTF-8 and strict ascending order (hostile-payload test). en-US 1,546,154 B -> 866,313 B (-44 %); hi-Latn core words for the same data would be about 40 % smaller than v2.
RAM unchanged in design: only the shards touched by lookups are decompressed, bounded by the LRU budget; protect-only packs are consulted per word (one small shard) and skipped for fuzzy candidate generation.

## Quality gates enforced by the build (`scripts/build_dictpacks.py`) and tests
* Rule sources that are valid words are dropped (except explicit apostrophe rules); rule targets must be valid.
* Cross-language shadowing is blocked (a Hinglish spelling can never hide an English typo rule).
* Attested Hinglish spelling variants are *valid*: the engine never standardises a user's spelling.
* Frequencies are range-checked into u32.
* Release-gating tests run the **real shipped packs**: every valid word of both languages must stay unchanged; typo-correction
  accuracy is measured with reproducible random typos (see README numbers).

## Planned / user-run ingestion (needs network access the build sandbox lacks)
* **Aksharantar** (AI4Bharat): per-row licensing (mined rows CC0, manual rows CC-BY; an older card revision said CC BY-NC).
  `scripts/ingest_hinglish_corpora.py` accepts only sources you allow-list and rejects "Dakshina" rows by default (the curated core tier uses Antigravity's build, which includes them with the creators' permission).
* **IndicCorp v2** (AI4Bharat): used only to *rank* Hindi words by frequency (Devanagari never enters the app). The AI4Bharat
  README says CC0; a government data-portal listing shows CC BY-SA 4.0. **The project owner has confirmed CC0 as the more recent and
  accurate licence and decided to include it.** Keep the exact revision and the quoted README licence sentence in `PROVENANCE`.

## Excluded by policy (incompatible with an MIT/Apache core)
* Birkbeck spelling corpus - CC BY-NC-SA 3.0.
* **Wikipedia community typo data (RegExTypoFix + "Lists of common misspellings/For machines") - CC BY-SA 4.0.** Not part of the core or default packs. Ships as a separate,
  decoupled optional data pack `Dictionaries/Optional/en-US-msp.acpack` plus plain-text files in `Dictionaries/Optional/en-US-msp/` (`en-US-msp.tsv`, `skipped_rules.tsv`,
  `MANIFEST.json`, `ATTRIBUTION.md`, `README_DATA.md`, and the CC BY-SA legal text when fetched). No Wikipedia-derived rule exists in program source code. Off by default
  (`optional-packs enable en-US-msp` or Settings). Pipeline: `scripts/wikipedia_typos.py fetch` (one explicit network step, exact revision ids, sha256) then `... build`
  (see below). Notice: `LICENSES/optional/WIKIPEDIA_MISSPELLINGS_NOTICE.md`. Other languages: non-English RETF lists (Wikidata Q6585066) are not compiled yet (proposed:
  needs a vocabulary per language; the compiler is language-agnostic apart from the vocabulary and the word regex).

### Wikipedia typo pipeline (rc3)
* **No regex at runtime.** RETF rules are expanded at build time into static word -> word rules served by the existing prefix-bucketed rule shards (O(1) per word).
* **Regex safety.** The RETF `find` pattern is never executed. A strict recursive parser accepts only literals, escaped punctuation, `[classes]`, `(groups|alternation)`, `(?:...)`, `?`
  and `\b` at the pattern's start/end; `* + {m,n} . ^ $ \w \s`, lookaround, flags and spaces are rejected, so catastrophic backtracking is impossible; a 256-variant cap bounds each rule;
  `$1`-style backreferences are substituted from the enumerated captures.
* **Boundaries.** `\b..\b` -> whole-word pair; one boundary -> prefix/suffix rule expanded only over real vocabulary words; no boundary (substring rule) -> rejected.
* **False-positive gates.** Rejected: wiki markup, `_`-prefixed rules, multi-word/context rules, case-sensitive proper-noun style rules, typos that are valid words, targets that are not valid words,
  conflicts with the core rules, rules naming one typo with different corrections.
* **Tiers.** Flat-list entries and whole-word RETF typos of >= 5 letters -> category `community_misspelling` (silent). Short typos and vocabulary-derived forms -> `community_uncertain`:
  the engine fires them only at Aggressive level (new `EnginePolicy.allow_uncertain_community_rules`; the suggestions popup remains opt-in and separate).
* **Status (honest).** The pack currently shipped was built from the flat list only (revision 1199637275, captured by Antigravity, 3,555 rules after removing 393 already in the core). The RETF page could NOT
  be fetched in the build sandbox (no access to Wikipedia): the compiler is implemented and unit-tested on a synthetic fixture, but it has not run on the real RETF page. Run on your PC:
  `python scripts/wikipedia_typos.py fetch` then
  `python scripts/wikipedia_typos.py build --retf datasets_optional/en-US-msp/raw/retf.txt --flat datasets_optional/en-US-msp/raw/flat.txt --manifest datasets_optional/en-US-msp/raw/fetch_manifest.json`
  and re-run `cargo test -p ac-dictpack --release` (the `community_pack` tests check the result), then send the printed statistics.