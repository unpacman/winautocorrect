# Attribution and licence - en-US-msp data pack

This data pack is derived from pages of English Wikipedia written by **Wikipedia contributors** and is licensed under the
**Creative Commons Attribution-ShareAlike 4.0 International licence (CC BY-SA 4.0)**: https://creativecommons.org/licenses/by-sa/4.0/
The full legal text is in `LICENSE-CC-BY-SA-4.0.txt` when it was fetched with the data (see `fetch`), otherwise at https://creativecommons.org/licenses/by-sa/4.0/legalcode.txt.

You may copy, redistribute and adapt this data, including commercially, provided you give attribution, indicate changes, and license your adaptations of the
data under CC BY-SA 4.0 as well. The WinAutoCorrect program itself is separate software under MIT OR Apache-2.0: it only reads this data file at run time and
contains none of this data in its source code.

## Sources
- **Wikipedia:AutoWikiBrowser/Typos** - https://en.wikipedia.org/wiki/Wikipedia:AutoWikiBrowser/Typos
  - authors: see the page history https://en.wikipedia.org/w/index.php?title=Wikipedia:AutoWikiBrowser/Typos&action=history
  - revision id: 1386760905 (2026-11-20T11:33:00Z)
  - fetched: 2026-12-10T18:53:45Z ; file `retf.txt` sha256 82adc4eb329ad574bd75b8a8a98cc5f83ded86729ebd58b9cf0c247e2abd62d0 ; provenance: recorded by `wikipedia_typos.py fetch`
- **Wikipedia:Lists of common misspellings/For machines** - https://en.wikipedia.org/wiki/Wikipedia:Lists_of_common_misspellings/For_machines
  - authors: see the page history https://en.wikipedia.org/w/index.php?title=Wikipedia:Lists_of_common_misspellings/For_machines&action=history
  - revision id: 1199637275 (2024-01-27T15:31:36Z)
  - fetched: 2026-12-10T18:53:45Z ; file `flat.txt` sha256 3b6a9290e5aaad968da7ec769a5174adb45247688ef7ae097fd2dd80237a3050 ; provenance: recorded by `wikipedia_typos.py fetch`

## Changes made (compilation and filtering)
- RETF regular-expression rules were expanded at build time into explicit word pairs using a restricted, non-executing parser; unsupported or context-dependent rules were dropped.
- RETF rules rejected: wiki markup, multi-word or context rules, `_`-prefixed rules, substring rules without word boundaries, case-sensitive proper-noun style rules.
- Flat-list entries with several alternative corrections were dropped, as were entries that are not a plain word, whose typo is a valid English word, or whose correction is not a valid word.
- Pairs kept only when the typo is not a valid English word, the correction is, and neither contradicts the core dictionary; conflicting rules were dropped.
- Entries were lower-cased and tagged `auto` (silent) or `uncertain` (Aggressive level only).
- Build statistics: {"flat": {"ambiguous": 207, "kept": 3948, "not_plain": 51, "source_is_valid_word": 26, "target_not_valid": 78}, "retf_pairs_candidate": 28114, "retf_rules_read": 4264, "rules_auto": 15575, "rules_shipped": 15703, "rules_uncertain": 128, "skipped_by_reason": {"affix_rule_no_vocabulary_match": 91, "already_in_core_rules": 948, "case_sensitive_rule": 2546, "conflict_between_rules": 6, "conflicts_with_core_rule": 2, "identical": 8, "multiword_or_context_rule": 311, "not_a_single_word": 1900, "private_underscore_rule": 10, "substring_rule_no_word_boundary": 31, "target_not_valid_word": 10269, "typo_is_valid_word": 32, "unsupported_syntax": 1565, "wiki_markup": 61}}
