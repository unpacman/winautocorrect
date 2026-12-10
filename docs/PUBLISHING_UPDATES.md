# Publishing dictionary updates (maintainers)

1. `python scripts/publish_update.py keygen --out-dir keys/` - **keep `update_private.b64` secret** (never commit it).
2. Rebuild packs (`python scripts/build_dictpacks.py`), bump the revision.
3. `python scripts/publish_update.py build --key keys/update_private.b64 --out-dir site/ --lang en-US=Dictionaries/Languages/en-US.acpack --revision 2`
   writes `manifest.json`, `manifest.json.sig` and the pack files. Publish `site/` over HTTPS (GitHub Pages/Releases).
4. Users run `AutoCorrect update-config --url https://.../manifest.json --key <update_public.b64>` then `AutoCorrect update`.

What the app enforces: HTTPS only; Ed25519 signature by a user-configured key (none configured = refuses); size caps;
SHA-256 per pack; pack language/licence must match the signed manifest; strict entry validation; additive merge (only
`removed_words` listed in the signed manifest can disappear); share-alike/NC/GPL licences require `optional_community`;
new revision installed as a new file, state switched atomically, previous revision kept for rollback.
`crates/ac-update/tests/fixtures/` holds a Python-signed manifest that the Rust verifier is tested against (test key only).
