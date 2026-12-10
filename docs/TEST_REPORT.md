# Test report (release candidate 1)

Environment: Ubuntu 24.04 sandbox, rustc/cargo/clippy 1.100.0, Python 3.12; Windows targets checked by cross-compilation only.
Nothing in this report was run on Windows.

## Results
| Check | Command | Result |
|---|---|---|
| Format | `cargo fmt --all -- --check` | clean |
| Lint (Linux, all targets) | `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| Lint (Windows) | `cargo clippy --workspace --lib --bins --target x86_64-pc-windows-gnu -- -D warnings` | clean |
| Unit/integration (debug) | `cargo test --workspace` | **137 passed, 0 failed** |
| Release dictionary gate | `cargo test -p ac-dictpack --test shipped_packs --release` | **10 passed** (full 82,853 + Hinglish sweep) |
| Python tooling | `python -m unittest scripts/tests/*.py` | 7 passed |
| Licence audit | `python scripts/gen_license_report.py` | 261 crates, no disallowed licence |
| Real-binary MCP smoke | `AutoCorrect mcp serve` driven over stdin/stdout | initialize, tools/list, check_text, add_words (+backup), list_backups, clean exit, 0 stderr |
| Pack reproducibility | `python scripts/build_dictpacks.py` twice | identical SHA-256 |

Tests by area (counts): engine 13; dictpack format/fuzz/pack-fuzzy/shipped 5+6+5+10; storage 7+10 (crypto/KDF/safe_join/proptest); update 2+8 (signature,
tamper, hash, language/licence mismatch, additive merge, rollback, scheduling, URL policy, real HTTP, Python-signed manifest);
MCP agent 7 (protocol revisions, preview-by-default, protected keys, backups/retention, fail-closed, auto-rollback, consent gate, guide-vs-allow-list consistency);
service 8+12+2 (governor, learning, live update, optional packs, cross-process reload, hostile MCP/import inputs); CLI 19 (incl. stdio loop, help-index
coverage); OS/pipeline 18 (key classification, untrackable-key safety, worker); GUI 5 (tooltip coverage, import/export model).

## Measured quality (shipped data, reproducible seeds)
* 0 of 82,853 English words and 0 of the Hinglish words altered by non-rule logic (both packs mounted).
* Typos (omission/transposition/duplication) - English top-20k: 78.5% corrected correctly, 0 wrong, 21.5% left alone.
  Hinglish (both packs): 57.5% right, 1 wrong of 2,743.
* Aggressiveness (3,000 typos): conservative 2333 right/1 wrong; balanced 2334/1; aggressive 2533/6.
* Full English dictionary decodes to 3.46 MB RAM (2.0x its 1.76 MB uncompressed size).

## Not verified / limits
* Everything Windows-specific (see PROJECT_STATUS.md). No microbenchmark of end-to-end keystroke latency was possible.
* Hinglish typo coverage is limited by a hand-authored lexicon until P1/P2 ingestion; no language-affinity scoring.
* The pack gate in plain debug `cargo test` samples every 16th word; the full sweep runs with `--release` (and in verify scripts).
* MCP 2026-07-28 `server/discover` field names follow the changelog summary, not the full schema.
* Edge: the Wikipedia/Aksharantar/IndicCorp data are not yet ingested; their scripts are tested on synthetic data only.
