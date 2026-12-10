# Audit of Antigravity's Hinglish deliverable (claude_packages.7z)
Everything below was checked by the lead engineer in the Linux sandbox. "Verified" = measured against the files; "not verified" = taken from the report only.

## Inventory (all 14 packages opened; row counts equal MANIFEST.json)
| Package | File | Rows | Notes |
|---|---|---|---|
| pkg_01 | variants_aksharantar_indiccorp_freq50plus.tsv | 320,825 canonical (841,832 variants) | Latin file, freq 50..252,893,035; 0 format violations; 11,045 spellings with a letter repeated 3+ times |
| pkg_01 | devanagari_to_hinglish_freq50plus.tsv | 368,961 | origin: 221,459 aksharantar / 147,502 translit |
| pkg_01 | p1_output/ (Aksharantar, IndicCorp, Wikipedia evidence) | 16 files | commit hashes, IndicCorp CC0 README quote, Wikipedia misspellings page (revid 1199637275; 4,310 `->` lines; reserved for an optional en-US-msp pack, CC BY-SA, not shipped) |
| pkg_01 | hinglish_build/scripts (9 scripts), phase1/2 summaries, translit_benchmark.txt | - | Antigravity's own pipeline; scripts not re-run |
| pkg_02 | freq 10-49: dev 648,265 / Latin 528,717 | | translit 57 % of dev rows |
| pkg_03 | freq 0 (dev only) 215,674 | | 96 % aksharantar-origin: attested romanisations of words never seen in IndicCorp |
| pkg_04 | freq 5-9: dev 630,393 / Latin 495,289 | | translit 76 % |
| pkg_05 | freq 3-4: dev 805,041 / Latin 612,409 | | translit 87 % |
| pkg_06/07 | freq 2 dev parts 517,320 + 517,320 | | translit ~93 % |
| pkg_08 | freq 2 Latin 770,834 | | |
| pkg_09-12 | freq 1 dev parts 4 x ~797k | | translit ~98 % |
| pkg_13/14 | freq 1 Latin 1,186,104 + 1,186,103 | | |
Latin canonicals are disjoint across tiers (0 overlap, verified). All Latin files: 0 Devanagari, 0 regex violations.

## Findings
1. **Generated spellings are weak evidence.** Antigravity's own benchmark (translit_benchmark.txt, not re-run) reports the transliterator's canonical spelling equals a human romanisation only 43 % of the time (60.8 % per word); Dakshina-sourced references agreed least (29.9 % exact). So generated-only spellings (origin `translit`) are treated as low-trust: used only as protect-only entries for words with corpus freq >= 50.
2. **The low tiers are mostly noise by volume.** freq 1-2 tiers are 93-98 % generated; ~3 % of spellings have letter runs like `meeen`/`waaleee`; the freq-1 Latin files alone hold 2.4 M canonicals. Not usable as default dictionaries.
3. **Report claims contradicted:** (a) "clean" - 98 spellings in pkg_01 equal English typo-rule sources (dont, alot, definately ...): the pack builder drops them, Antigravity's filter did not; (b) Dakshina was in the data although the project log recorded it as excluded - since resolved by the owner's decision (see LICENSES/data/Dakshina_PERMISSION.md).
4. **Shadowing is the main risk, not size.** Merging the 1.07 M words of pkg_01 into one pack raised wrong corrections 1 -> 20; merging a freq >= 1000 core without a guard cost 195 English corrections (3099 -> 2904) with both default packs mounted. Fixed by the English-proximity guard and the protect-only flag (docs/DATA_SOURCES.md).
5. **Nothing useful was found that is not now used**, with these exceptions kept as future options: Wikipedia misspellings (optional en-US-msp pack), the Devanagari->Latin tables (could drive a per-user "learn my spelling" feature), the build scripts (not adopted; our own scripts are deterministic and tested), freq 0-2 attested spellings (now inside `hi-Latn-ext`), translit-only tail below freq 50 (deliberately not shipped).
6. Not verified: IndicCorp token counts (6.0 B) and the 8 Aksharantar source labels beyond the sources_report.txt contents; the per-source Dakshina row count (17,558 after filtering) comes from the report only.
