# Research findings (retrieved this session) — evidence levels

Legend: **VERIFIED** = read at the primary source this session · **SECONDARY** = only via a mirror/third-party citing the primary · **UNVERIFIED** = not retrieved.

## Data licences (decide what may ship in default packs)
| Item | Finding | Level | Decision |
|---|---|---|---|
| SCOWL | Permissive "MIT-like" notice: copy/modify/distribute/sell allowed if the copyright + permission notice are kept. The collective work embeds third-party notices that must travel with any derived list: Princeton WordNet (inflection DB), Ispell BSD-style (VARCON), UKACD (levels ≥ 80, verbatim text required), plus public-domain lists (Moby, 12Dicts, ENABLE, Kelk). Text read from Debian's packaged copy of the SCOWL README (v7.1 era). The current upstream `Copyright` file could not be fetched (not in prior results) and the GitHub README only says "MIT-like licence". | VERIFIED (7.1 text) / SECONDARY (current) | OK to ingest **levels ≤ 60 only**; ship the full SCOWL notice block. Re-read upstream `scowl/Copyright` at ingest time. |
| SymSpell English freq list | Code is MIT; the 82,765-word list = Google Books Ngram (CC BY 3.0, attribution) ∩ SCOWL. | VERIFIED (previous session) | Attribute **both**; include SCOWL notices. |
| Aksharantar | Current dataset card: mined data (Samanantar, IndicCorp) and "existing sources" CC0; manually collected data CC-BY; front matter just `license: cc`. An earlier revision's front matter said `cc-by-nc-4.0`. `source` can be "Dakshina Dataset". Card also states "We do not own any of the text". | VERIFIED | Ingest per-row on `source`; **drop Dakshina rows and anything unaudited**; pin the dataset revision; keep CC-BY attribution for manual rows. CC0 packaging does not relicense underlying third-party text. |
| IndicCorp v2 | AI4Bharat's HF README: "released under a CC-0 license". A government data-portal listing of "IndicCorpV2" shows **CC BY-SA 4.0**. | VERIFIED (conflict) | **Unresolved.** Do not bundle IndicCorp-derived data until the conflict is resolved with AI4Bharat. |
| Dakshina | README at the Google repo: **CC BY-SA 4.0**. Repo archived 2026-04-19. | VERIFIED | **Exclude** from core and default packs (share-alike). |
| Birkbeck spelling-error corpus | Oxford LLDS record ota:0643: **CC BY-NC-SA 3.0**. | VERIFIED | **Exclude** (non-commercial + share-alike). |
| Samanantar licence | Not retrieved. | UNVERIFIED | Treat Samanantar-sourced rows as unaudited until checked. |

## Win32 behaviour (Microsoft Learn)
- `LowLevelKeyboardProc` — hook runs in the installing thread (needs a message loop); must return within `LowLevelHooksTimeout` (max 1000 ms since Win10 1709); **on timeout the hook is silently removed (Win7+), with no notification**; docs recommend a dedicated hook thread that hands work to another thread and returns immediately. The callback runs *before* the key's async state updates, so `GetAsyncKeyState` is unreliable for the key being processed. **VERIFIED.** → matches `windows_impl.rs`/`worker.rs` design; the watchdog in `windows_runtime.rs` exists because of the silent removal. We query only *other* (already-pressed) modifiers.
- `ToUnicodeEx` — `wFlags` bit 2 = "keyboard state is not changed" (**Windows 10 1607+**); return `< 0` = dead key; layouts may return several chars / surrogate pairs; a previously stored dead key can change the result. **VERIFIED.** → minimum supported OS is **Windows 10 1607**; dead/multi results become `Untrackable`.
- UI Automation `CurrentIsPassword` — "whether the element contains a disguised password"; Windows 7+. **VERIFIED.** Whether Chromium/Electron/Firefox populate it in practice is **UNVERIFIED** (hardware test D).
- Not yet retrieved: `SendInput`/`LLKHF_INJECTED` loop-prevention text, UIPI/UAC elevation semantics for `OpenProcessToken`, clipboard sequence numbers. Implementation exists but those doc claims are **UNVERIFIED**.
- Alternative noted by the docs: Raw Input can monitor keyboard asynchronously without hook timeouts; not adopted (needs injected-event provenance and per-key translation context).

## Crypto
- OWASP Password Storage Cheat Sheet (primary): Argon2id minimum **19 MiB, t=2, p=1**. **VERIFIED.** RFC 9106 §4 "second recommended option" **64 MiB, t=3, p=4** — **SECONDARY** (RFC text itself not fetched).
- Project defaults: m=64 MiB, t=3, p=1 → above the OWASP minimum, equal to RFC option 2 except p. Decrypt-side bounds (m 8–256 MiB, t 1–10, p 1–4) are enforced **before hashing** and covered by `crates/ac-storage/tests/security_fuzz.rs`. No change made.
- Salt/nonce: now drawn with `getrandom::fill` (fails closed on error); test asserts no reuse across encryptions; all header fields are authenticated or validated (tested).

## Still to research / do (not done this session)
SCOWL upstream Copyright re-read; RFC 9106 primary text; `SendInput`/UIPI/clipboard-sequence docs; spelling-design sources (Norvig/SymSpell/QWERTY) vs thresholds `score ≥ 0.86`, `margin ≥ 0.14`; AutoHotkey/Endolith `-ign`→`-ing` lessons vs `builtin_data.rs`; Samanantar licence.
