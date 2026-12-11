# Third-Party Licenses & Attribution Notices

WinAutoCorrect's program code is dual-licensed under MIT OR Apache-2.0 (texts: `LICENSE-MIT`, `LICENSE-APACHE`; attribution summary: `NOTICE`, all in the
repository and release root). Data and fonts listed below keep their own licences. The sections further down were written as the project grew;
where an early section says "planned" or "pending", the later sections ("Licence texts now included", "Hinglish packs") record the current state.

## Direct Rust Crate Dependencies (Statically Linked)
- `serde`, `serde_json` — MIT OR Apache-2.0
- `thiserror` — MIT OR Apache-2.0
- `crossbeam-channel` — MIT OR Apache-2.0
- `parking_lot` — MIT OR Apache-2.0
- `argon2` — MIT OR Apache-2.0
- `chacha20poly1305` — MIT OR Apache-2.0
- `rand_core` — MIT OR Apache-2.0
- `zeroize` — MIT OR Apache-2.0
- `base64` — MIT OR Apache-2.0
- `clap` — MIT OR Apache-2.0
- `eframe`, `egui` — MIT OR Apache-2.0
- `windows-sys` — MIT OR Apache-2.0
- `flate2` (with `miniz_oxide`), `crc32fast` — permissive (MIT and/or Apache-2.0 and/or Zlib); exact SPDX expressions to be generated from `Cargo.lock` by `cargo about`/`cargo deny` in the release-candidate milestone

## Built-In Dictionary & Rule Provenance
The built-in V1 starter vocabulary and misspelling rules in `crates/ac-core/src/builtin_data.rs` were authored cleanly for this codebase without copying GPL-licensed external rule files verbatim. Before bundling any larger external English wordlist or AHK rule set in future releases, verify its license compatibility (e.g., SCOWL/MIT/Public Domain) and record full attribution here.

## Bundled Fonts (via `eframe` feature `default_fonts` -> `epaint_default_fonts`)
These font files are compiled into `AutoCorrect.exe` and are NOT covered by the project's MIT OR Apache-2.0 license. Per the `epaint_default_fonts` source tree (docs.rs) and downstream NOTICE files, the bundled faces and licenses are:
- Ubuntu Light — Copyright 2011 Canonical Ltd., **Ubuntu Font Licence 1.0** (`UFL.txt`)
- Hack Regular — MIT (Source Foundry; derived from Bitstream Vera / DejaVu)
- Noto Emoji Regular — **SIL Open Font License 1.1** (`OFL.txt`)
- emoji-icon-font — MIT
Status: **resolved** - the licence texts are now shipped in `LICENSES/bundled/` (see "Licence texts now included" below). Historical note: the exact font set depends on the pinned `epaint_default_fonts` version (this workspace pins `eframe`/`egui` 0.29). Before release, confirm the font files and license texts in the vendored crate and ship the full license texts alongside the executable (e.g., `LICENSES/fonts/`).

## Dictionary Data Sources (planned ingestion; not yet bundled at scale)
- SymSpell `frequency_dictionary_en_82_765.txt`: the SymSpell *code* is MIT (Wolf Garbe), but the project author states this file was created by intersecting **Google Books Ngram** data (Creative Commons Attribution 3.0 Unported; attribution required) with **SCOWL**. The data file therefore carries those upstream terms, not only MIT. Required: attribution to Google Books Ngram Viewer and the SCOWL copyright/license notice (SCOWL license text still to be verified and recorded here) before bundling.
- AI4Bharat Aksharantar (Hinglish source): per its dataset card, mined pairs are CC0, manually collected data and the benchmark are CC-BY 4.0. Earlier card revisions carried inconsistent license metadata (including a CC BY-NC 4.0 reference) and listed Dakshina as a possible `source` value. Ingestion MUST filter on the per-row `source` field, exclude any source not individually audited, and record the exact dataset revision used. Dakshina-derived rows (CC-BY-SA-4.0 upstream) are included only under the permission of the Dakshina creators held by the project owner (see the Hinglish packs section below).
- Birkbeck Spelling Error Corpus: CC BY-NC-SA 3.0 — internal evaluation only, never bundled.


---

## Added in the dependency upgrade (see `LICENSES/DEPENDENCY_LICENSES.md` for the full generated list)

- `unicode-normalization`, `unicode-properties`, `unicode-ident`: `(MIT OR Apache-2.0) AND Unicode-3.0` — the Unicode-3.0 licence text must be retained.
- `windows` / `windows-sys` / `windows-core`: MIT OR Apache-2.0 (Microsoft).
- `getrandom`: MIT OR Apache-2.0. `parking_lot` 0.13, `crossbeam-channel`: MIT OR Apache-2.0.
- `self_cell`: dual `Apache-2.0 OR GPL-2.0-only` — **Apache-2.0 elected**; GPL does not apply.
- `epaint_default_fonts` (via egui/eframe `default_fonts`): bundles fonts under **OFL-1.1** and the **Ubuntu Font Licence 1.0**. Their full licence texts must be shipped with the binary (copy them from the vendored crate sources into this file before a release). At runtime the Settings window additionally *loads* Nirmala UI from the user's Windows installation as a fallback font; it is not redistributed.
- `argon2`, `chacha20poly1305` (RustCrypto): MIT OR Apache-2.0.

## Data attribution to carry when full corpora are ingested (see `docs/RESEARCH_FINDINGS.md`)
SCOWL (Kevin Atkinson; incl. Princeton WordNet, Ispell, public-domain lists), Google Books Ngram (CC BY 3.0), SymSpell (MIT), Aksharantar (CC0 / CC-BY per row), IndicCorp v2 (CC0 per its README; frequency ranking only), Dakshina (CC BY-SA 4.0; used with the creators' permission - see LICENSES/data/Dakshina_PERMISSION.md). **Excluded:** Birkbeck (CC BY-NC-SA 3.0).

## Added with signed dictionary updates and the agent MCP server
- `ed25519-dalek`, `curve25519-dalek`, `subtle`, `ed25519`: BSD-3-Clause (and/or Apache-2.0/MIT) - Ed25519 signature verification.
- `sha2`: MIT OR Apache-2.0.
- `ureq` + `rustls` + `rustls-webpki` + `ring` + `untrusted`: network code used ONLY for explicit dictionary updates (MIT/Apache-2.0/ISC; `ring` is `Apache-2.0 AND ISC`).
- `webpki-roots`: Mozilla CA root certificates, **CDLA-Permissive-2.0** (permissive data licence; include its text in release notices).
- Data: SymSpell frequency lists (code MIT; lists derived from Google Books Ngram **CC BY 3.0** + SCOWL). See `docs/DATA_SOURCES.md` and `LICENSES/data/`.

## Licence texts now included in the repository (release gate: ship the `LICENSES/` folder with the app)
- `LICENSES/data/SCOWL_Copyright.txt` - the complete current upstream SCOWL Copyright file (Kevin Atkinson; includes the notices of
  the lists it incorporates). Retrieved from github.com/kevina/wordlist (scowl/Copyright). Redistribution of the English dictionary
  requires this notice.
- `LICENSES/data/SYMSPELL_MIT_LICENSE.txt` - SymSpell code licence (the frequency lists' provenance is in docs/DATA_SOURCES.md).
- `LICENSES/bundled/OFL.txt`, `UFL.txt`, `Hack-Regular.txt`, `egui-icons.txt`, `emoji-icon-font-mit-license.txt` - licences of the fonts
  bundled by egui/eframe `default_fonts` (OFL-1.1, Ubuntu Font Licence 1.0, MIT/OFL variants), copied verbatim from `epaint_default_fonts` 0.37.0.
- `LICENSES/bundled/webpki-roots-CDLA-Permissive-2.0.txt` - Mozilla CA bundle licence (used only by the optional update transport).

## Hinglish packs (`hi-Latn`, `hi-Latn-ext`, `hi-Latn-ambig`)

The Hinglish dictionary packs are licensed under the **MIT** licence (pack metadata `license: "MIT"`), consistently in
`datasets/*/source.json`, the pack builders, the shipped `.acpack` files and the documentation. Provenance and attribution:

- AI4Bharat Aksharantar (Hindi romanisations): mined pairs CC0, manually collected data CC-BY 4.0 - attribution required and given here.
- AI4Bharat IndicCorp v2 (Hindi): used only to rank words by frequency (CC0).
- Romanisation data from the Dakshina dataset (Google Research): used in this open-source project with the permission of the dataset's creators (obtained by the project owner; the correspondence is private and is deliberately not included).
- Hand-curated Hinglish spellings (`scripts/gen_hinglish_lexicon.py`): original work, MIT.

The `hi-Latn-ext` and `hi-Latn-ambig` packs are *auxiliary* (protect-only) resources, not selectable languages.
