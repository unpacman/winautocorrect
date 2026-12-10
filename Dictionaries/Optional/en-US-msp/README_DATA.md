# en-US-msp data files (schema)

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
