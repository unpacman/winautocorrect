# Contributing
* Setup: Rust 1.95+, Python 3. `cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`.
* Windows code lives in `ac-os` (`windows_impl.rs`, `windows_runtime.rs`, `uia.rs`) and `ac-app/background.rs`; keep `unsafe` blocks
  narrow with `// SAFETY:` comments. Check cross-targets: `cargo check --workspace --lib --bins --target x86_64-pc-windows-gnu`.
* Dictionaries: edit `datasets/*/ingest/` and rebuild with `scripts/build_dictpacks.py`; the shipped-pack tests are the gate
  (no valid word may change). Never add data without recording source + licence in `docs/DATA_SOURCES.md`. No GPL/NC/SA data in core.
* Every new GUI widget needs a tooltip (a test enforces it); every new CLI command needs help text and an entry in `HELP_INDEX`.
* Any new change path for agents must go through the MCP safety pipeline (plan -> backup -> apply).
* Be honest in PRs about what was run on Windows versus only compiled.

## Licence of contributions
Unless you explicitly state otherwise, any contribution you intentionally submit for inclusion in this project, as defined in the
Apache-2.0 licence, is dual-licensed as `MIT OR Apache-2.0`, without any additional terms or conditions. Keep existing copyright,
licence and attribution notices (NOTICE, LICENSES/, pack metadata) intact, and record the source and licence of any new data in
`docs/DATA_SOURCES.md` and `NOTICE`.
