# WinAutoCorrect 0.1.0 - release report (what is verified, and where)

Status words: **Linux-CI** = executed on a GitHub Ubuntu runner; **Windows-CI** = executed on a GitHub Windows runner
(non-interactive session); **Not verified** = never run on a real interactive Windows desktop.

## Verified
- Linux-CI: `cargo fmt --check`, `cargo clippy --workspace --all-targets -D warnings` (ac-os excluded: Win32-only),
  `cargo test --workspace --release` (all crates), Python tests (23), secret scan (0 findings).
- Windows-CI: `cargo fmt`, `cargo clippy -D warnings` (all crates incl. `ac-os` Win32 code), `cargo test --workspace` (debug),
  `cargo test -p ac-dictpack --release` (full dictionary accuracy gates), release build of `AutoCorrect.exe`, portable zip packaging.
- Real Wikipedia data: RETF (rev 1386760905) + flat list (rev 1199637275) fetched on a GitHub runner and compiled:
  4,264 RETF rules read, 28,114 candidate pairs, 15,703 shipped (15,575 silent, 128 aggressive-only), see `docs/reports/`.
- Windows-only defects found by Windows-CI and fixed: line-ending conversion broke the byte-exact signed fixture (`.gitattributes`);
  the MCP loopback listener dropped clients because accepted sockets inherit non-blocking mode on Windows.
- Other fixes: Hinglish auxiliary packs (`hi-Latn-ext`, `hi-Latn-ambig`) are now classified as auxiliary (not languages) in CLI/GUI/agent status,
  with parent-language cascade on unload; Hinglish pack licence metadata is MIT everywhere (packs rebuilt, deterministic); Wikipedia community rules
  can no longer rewrite words that a Hinglish pack lists as valid (52 real overlaps found, e.g. "dum"); rejected packs are reported in `status` as
  `pack_problems` even with diagnostics off.
- Tests added: 8 pack-role/corruption/concurrency tests (malformed, truncated, bit-flipped, wrong-size, missing, directory; previous packs stay
  usable; startup survives corrupt packs; repair and recovery), 1 real-data community-pack guard test.

## Not verified (needs a real interactive Windows session)
Low-level keyboard hook behaviour in real applications, SendInput/clipboard injection, Backspace-undo in real apps, password-field exclusion,
IME/TSF, tray icon and settings window rendering/DPI, autostart, SmartScreen/antivirus reaction to an unsigned hooking exe, long-running soak.
Use `docs/WINDOWS_TEST_CHECKLIST.md`. The executable is **unsigned** (see `docs/SIGNING.md`).

## Decisions
No update host (manual updates, `docs/UPDATING.md`); no signing key (unsigned); no security contact (`SECURITY.md`); exposed token treated as revoked,
no token found in project files, archives or history; Hinglish packs stay MIT with Dakshina creators' permission (private, not included).

## Known limitations
Per-row provenance of Dakshina-derived spellings is not retained; the accuracy gate uses synthetic typos (no independent real-typing corpus);
the GUI was reviewed from code only (not rendered), see PR notes.
