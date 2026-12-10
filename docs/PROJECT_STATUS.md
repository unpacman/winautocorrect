# Project status (single source of truth; resume here after any interruption)

Last updated: release candidate 3 (rc3), Linux-sandbox verification complete. If you only send `continue`, resume from "Next actions".
Status words: IMPLEMENTED / VERIFIED-LINUX / UNVERIFIED-WINDOWS / PROPOSED / INCOMPLETE.

## Completed and VERIFIED-LINUX (rc3 run: `cargo test --workspace --release --no-fail-fast` = 150 passed, 0 failed; clippy `-D warnings` clean; `cargo fmt --check` clean; Python tests 23/23)
* Engine, rules, protection layers, aggressiveness presets (now also gating `community_uncertain` rules), personal dictionary, learning (opt-in), stats (opt-in), NFC.
* Pack format v3 (front-coded binary vocab/bigram shards, 1-byte frequency: exact <= 16, then log scale <= 5 % error, idempotent re-encode; protect-only header flag; v1/v2 readable; hostile-payload bounds checks).
  English pack 1,546,154 -> 866,385 B (-44 %). Cold-shard p50: en-US 249 us, hi-Latn 157 us, hi-Latn-ext 1.1 ms.
* Hinglish tiers: `hi-Latn` core (407 KB; curated + 29,937 corpus words, English-proximity guarded), `hi-Latn-ext` (6.26 MB, 1.65 M spellings, protect-only, mounted lazily), optional OFF `hi-Latn-ambig` (2.27 MB, 792k spellings).
  Gate (both default packs + ext mounted): English 3048 right / 0 wrong / 899 untouched of 3947 (English alone 3099/0/848); Hinglish 1293 / 1 / 1449 of 2743. 0 valid words auto-corrected in the sweeps.
* Wikipedia community typo pipeline: `scripts/wikipedia_typos.py` (fetch + build), 16 unit tests on a synthetic fixture, runtime gating tests, packaging gate. Shipped pack built from the FLAT list only
  (revision 1199637275, 3,555 rules; 508/508 sampled rules fire; 0 valid words touched).
* Release packager: licence gates, optional packs copied with their data folders; CC BY-SA packs require ATTRIBUTION.md/MANIFEST.json/README_DATA.md (tested by dry run with a dummy exe).
* Storage, backups, update/rollback, MCP server, CLI, GUI logic (unit/integration tests), as in earlier milestones.
* Cross-compile: `cargo check --workspace --target x86_64-pc-windows-gnu` passes (compile only).

## Implemented but UNVERIFIED-WINDOWS
Keyboard/mouse hooks, ToUnicodeEx, tray/menu, UIA password probe, elevation detection, single-instance, SendInput replacement, clipboard preservation, Devanagari rendering, MSVC build, `verify.ps1`, `collect_windows_evidence.ps1`.

## INCOMPLETE / not done
* Real RETF page never fetched/compiled (no Wikipedia access in the sandbox): compiler exists, real-data behaviour unknown. Run the commands in docs/DATA_SOURCES.md on a PC with internet.
* Non-English RETF lists (Wikidata Q6585066): PROPOSED only.
* Update host + signing key, SECURITY.md contact, token revocation (owner actions); code signing; Windows live test campaign.
* Hinglish data has no per-row attested/generated flag (lost in Antigravity's aggregation); the hostile-payload test only asserts "no panic"; no cargo-fuzz of the v3 decoder.
* Gate typos are generated from the same lists that build the dictionaries (proxy metric); no held-out real-typo corpus.
* Protect-only companion packs (`hi-Latn-ext`, `hi-Latn-ambig`) appear in shipped-pack listings like languages (cosmetic UX question).

## Decisions on record
Dakshina-derived romanisations are included in the Hinglish packs with the dataset creators' permission, held privately by the owner and deliberately not reproduced anywhere in the repo (LICENSES/data/Dakshina_PERMISSION.md is a status note only).
Hinglish pack licence metadata = `MIT OR Apache-2.0` (matches the owner's existing hi-Latn choice; not independently assessed). Wikipedia data stays a separate CC BY-SA 4.0 optional pack, off by default.
Corrections to earlier reports: English "unchanged" in the first rc3 report held only with the English pack alone; the guard fixes most of the 195-correction loss (see docs/DATA_SOURCES.md).

## Antigravity audit
All 14 packages opened; see docs/ANTIGRAVITY_AUDIT.md. Nothing else from the archive is pending integration.

## Next actions
1. Owner: apply rc3 (docs/APPLY_RC3_STEP_BY_STEP.md), run `scripts\verify.ps1` on Windows and paste `verify_logs\SUMMARY.txt`.
2. Owner: run the RETF fetch/build commands (docs/DATA_SOURCES.md), paste the statistics.
3. Owner: give the Opus handoff package to the friend with the Claude Pro plan; bring the Opus report back; lead engineer executes the plan (Antigravity briefs for Windows-side work).
4. Then: update host/signing key, live Windows tests, release packaging.
