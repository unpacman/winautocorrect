# Handoff: how to continue in a NEW conversation of this Project

Written because the previous conversation grew too long. State at handoff: **release candidate 2 of the code is finished and verified on Linux
(137 Rust tests + 7 Python tests, clippy/fmt clean, release dictionary gate green, licence audit clean); Windows runtime still unverified; the
real Hinglish/IndicCorp/Aksharantar/Wikipedia data has been produced by Antigravity on the owner's PC but I have NOT yet seen or checked it.**

## 1. What to upload in the FIRST message of the new conversation (3 files, well inside the 20-file / 500 MB limits)
| File | Size | Why |
|---|---|---|
| `win-autocorrect-rc2-handoff.zip` | ~4 MB | the full project (source, docs, shipped packs, scripts, this handoff, the conversation log) |
| `claude_packages.7z` | ~117 MB | Antigravity's P1 deliverables + processed dictionary packages (pkg_01 ... pkg_14, REPORT_FOR_CLAUDE.md, MANIFEST.json) |
| *(optional)* `CONVERSATION_LOG.md` | ~50 KB | the owner's verbatim requirements; it is also inside the zip under `docs/`, so skip it unless you want it visible immediately |

Do NOT add the log or the zip to Project Knowledge (they would be re-loaded into context every chat). The Project's own instructions and the `autocorrect-windows`
memory file already persist automatically.

## 2. Paste this as the first message text (together with the attachments)
```
Resume WinAutoCorrect from the handoff.
1. Unzip the attached win-autocorrect-rc2-handoff.zip to /tmp/ws and read docs/HANDOFF_NEW_CONVERSATION.md, docs/PROJECT_STATUS.md and
   docs/CONVERSATION_LOG.md (Part A = my verbatim requirements; A8 = the workflow rules).
2. Run `bash scripts/sandbox_setup.sh` (rebuilds the Rust toolchain, Windows targets, mingw, 7-Zip), then export the PATH it prints.
3. The attached claude_packages.7z is Antigravity's output (P1 deliverables plus processed Hinglish dictionary packages). The sandbox has little disk:
   extract it SELECTIVELY (REPORT_FOR_CLAUDE.md, MANIFEST.json, pkg_01 and p1_output first), read REPORT_FOR_CLAUDE.md completely, and audit it
   before integrating anything. Do not assume any claim in it is true until you have checked it.
4. Tell me in plain language where we are, what you found in the report, and exactly what I should do next.
Rules: strict status honesty (implemented / tested / proposed / unverified); you do all testing; Antigravity agents never run tests; keep the project invariants;
update docs/PROJECT_STATUS.md after every step; if I only write "continue", resume from the last recorded step.
```

## 3. The first job: audit Antigravity's output (it did more than P1)
Antigravity's own summary (not verified by me) says it delivered: the 16 P1 files (Wikipedia raw page + revision + licence text, Aksharantar/IndicCorp cards, commit hashes,
schema samples, sources report), plus **its own processing pipeline** (scripts `count_shard_1..3.py`, `extract_aksharantar*.py`, `transliterator.py`,
`benchmark_translit.py`, `merge_and_build.py`, `rebuild_clean.py`) and **14 dictionary packages** pkg_01 (freq >= 50, claimed 99.57% coverage) ... pkg_14 (claimed 100%), with
`REPORT_FOR_CLAUDE.md` and `MANIFEST.json`. The raw downloaded datasets were deleted on its side; only metadata/samples/outputs remain.

What I must check before using any of it (nothing below has been checked yet):
1. **Licence/provenance:** which Aksharantar `source` values were allowed (Dakshina must be excluded; unclear sources excluded), dataset revisions recorded, the exact
   IndicCorp licence sentence, the Wikipedia revision id and its licence text. Update `docs/DATA_SOURCES.md` from facts, not from the report's claims.
2. **Method:** I had planned a join of Aksharantar romanizations with IndicCorp word frequencies. Antigravity instead wrote its own **transliterator**; romanizations it
   *generated* are synthetic spellings, not attested ones. Because every Hinglish spelling in the pack counts as a VALID word, over-generation silently reduces
   correction coverage and can shadow English typos. Inspect how synthetic vs attested spellings are labelled and decide what to ship.
3. **Hygiene:** Devanagari must not appear in data rows; no non-Latin junk; frequency-1 tails are mostly noise; collisions with English words and with English typo rules;
   size (the shipped hi-Latn pack is 35 KB today - the full set would be tens of MB: define a size/RAM budget and ship tiers, e.g. freq >= 50 core, rest optional).
4. **Integration + gates:** feed the chosen tiers through `scripts/build_dictpacks.py` (variants TSV format: `canonical<TAB>freq<TAB>v1,v2`), then run
   `cargo test -p ac-dictpack --test shipped_packs --release` (valid-word sweep for BOTH languages + measured accuracy). Any new false positive blocks the release.
5. **Wikipedia optional pack:** run `python scripts/ingest_wikipedia_misspellings.py --input <page_raw.txt> --revision <revid>`, review the stats, copy the pack to
   `dist/optional/` (packaging script then ships it in `Dictionaries/Optional/`).
6. P2 may be partly obsolete (Antigravity already produced data). Decide after the audit; if still needed I will issue a corrected P2.
Then: P3 (Windows build evidence) -> final live test (`docs/LIVE_TEST_GUIDE.md`).

## 4. Where everything is (in the zip)
`crates/` (ac-core engine, ac-dictpack, ac-storage, ac-update, ac-mcp, ac-os, ac-service, ac-cli, ac-gui, ac-app) - `Dictionaries/Languages/*.acpack` (built from `datasets/`) -
`scripts/` (build_dictpacks.py, gen_hinglish_lexicon.py, ingest_hinglish_corpora.py, ingest_wikipedia_misspellings.py, package_release.py, publish_update.py, sandbox_setup.sh,
scan_secrets.py, collect_windows_evidence.ps1, verify.ps1/.sh, tests/) - `docs/` (INSTALL, UserGuide, MCP, ARCHITECTURE, DATA_SOURCES, PUBLISHING_UPDATES, LIVE_TEST_GUIDE,
TEST_REPORT, PROJECT_STATUS, WINDOWS_TEST_CHECKLIST, RESEARCH_FINDINGS, agent_prompts/P1-P3) - `LICENSES/` (all notices incl. SCOWL, fonts, CA bundle, optional pack).

## 5. Environment cautions (learned the hard way; also in CONVERSATION_LOG Part B3)
Small disk (delete `target/`; extract archives selectively); 300 s per tool call (run builds/tests in chunks with `timeout`); never `pkill -f "cargo test"`;
Windows-only modules are not compiled by a Linux `cargo check` (also check `--target x86_64-pc-windows-gnu`); `--target ...-msvc` cannot be built on Linux (`ring`).

## 6. Decisions already made (do not re-ask)
IndicCorp v2 included (CC0 per owner). Wikipedia misspellings = optional CC BY-SA pack, off by default, shipped alongside with its own notice. Dakshina and Birkbeck excluded.
MSRV 1.95. `--password-stdin` replaces `--password`. Agents never run tests. MCP cannot edit exclusions / update source / keys / optional packs. All memory options off by default.

## 7. Open questions for the owner
Hosting URL for signed updates + signing key (`scripts/publish_update.py keygen`); code-signing certificate (SmartScreen); contact address for SECURITY.md.

## 8. Security record
An access token was mentioned by the owner late in the previous conversation. It was never visible to the assistant and was never written anywhere. The project tree and the
conversation log were scanned with `scripts/scan_secrets.py`: 0 findings. **The owner must revoke the token with the issuing service.**
