# Attribution and licence - en-US-msp data pack

This data pack is derived from pages of English Wikipedia written by **Wikipedia contributors** and is licensed under the
**Creative Commons Attribution-ShareAlike 4.0 International licence (CC BY-SA 4.0)**: https://creativecommons.org/licenses/by-sa/4.0/
The full legal text is in `LICENSE-CC-BY-SA-4.0.txt` when it was fetched with the data (see `fetch`), otherwise at https://creativecommons.org/licenses/by-sa/4.0/legalcode.txt.

You may copy, redistribute and adapt this data, including commercially, provided you give attribution, indicate changes, and license your adaptations of the
data under CC BY-SA 4.0 as well. The WinAutoCorrect program itself is separate software under MIT OR Apache-2.0: it only reads this data file at run time and
contains none of this data in its source code.

## Sources
- **Wikipedia:Lists of common misspellings/For machines** - https://en.wikipedia.org/wiki/Wikipedia:Lists_of_common_misspellings/For_machines
  - authors: see the page history https://en.wikipedia.org/w/index.php?title=Wikipedia:Lists_of_common_misspellings/For_machines&action=history
  - revision id: 1199637275
  - fetched: unknown ; file `flat.txt` sha256 3b6a9290e5aaad968da7ec769a5174adb45247688ef7ae097fd2dd80237a3050 ; provenance: supplied by the operator; not fetched by this tool (unverified)

## Changes made (compilation and filtering)
- Flat-list entries with several alternative corrections were dropped, as were entries that are not a plain word, whose typo is a valid English word, or whose correction is not a valid word.
- Pairs kept only when the typo is not a valid English word, the correction is, and neither contradicts the core dictionary; conflicting rules were dropped.
- Entries were lower-cased and tagged `auto` (silent) or `uncertain` (Aggressive level only).
- Build statistics: {"flat": {"ambiguous": 207, "kept": 3948, "not_plain": 51, "source_is_valid_word": 26, "target_not_valid": 78}, "rules_auto": 3555, "rules_shipped": 3555, "rules_uncertain": 0, "skipped_by_reason": {"already_in_core_rules": 393}}
