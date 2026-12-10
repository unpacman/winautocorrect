# Architecture

```
ac-core      pure engine: protected-token detection, rules, fuzzy ranking, aggressiveness, NFC. No OS, no I/O.
ac-dictpack  compressed ACPK1 packs: sharded, lazy, LRU cache (runtime budget, warm-all, pressure-aware eviction).
ac-storage   config, atomic writes, backups (incl. absent-file tracking), encrypted export (Argon2id + ChaCha20-Poly1305).
ac-update    signed (Ed25519) additive dictionary updates, versioned installs, rollback. ONLY crate with network code.
ac-mcp       MCP protocol + agent guide + safety pipeline (validate -> plan -> preview -> backup -> apply -> auto-restore).
ac-os        hooks, key classification, pipeline worker, clipboard/SendInput, tray (Windows code behind cfg(windows)).
ac-service   AppService: ties it together; resource governor; learning; implements the MCP host.
ac-cli / ac-gui / ac-app   CLI, egui settings window, single executable (background mode + on-demand settings process).
```
Invariants: engine/OS separation (traits); stale-input rejection; atomic writes + pre-change backups; offline-first;
bounded caches; minimal documented `unsafe`. Threads: main (tray loop) | platform host (hooks, tray, message loop) |
pipeline worker. Settings run in a separate process, so closing them frees all UI memory.
Data flow of a correction: hook -> classify key -> bounded queue -> worker -> engine -> verified focus check -> SendInput replace.
