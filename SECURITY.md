# Security policy

**Maintenance status.** WinAutoCorrect is a personal-use project. The owner does not run a security-response
process or a dedicated security contact, and the repository is not maintained as a public project after its initial
release. There is therefore **no guaranteed reporting channel or response time**. If you find a problem, open a
GitHub issue on the repository (do not include exploit details or private data in it); no private channel is promised.

**Threat model.** Untrusted dictionary updates, import files, language packs, MCP clients, and other local processes.

**Controls.** Signed and hashed dictionary updates (Ed25519 + SHA-256; refused when no trusted key is configured, which
is the shipped default), bounded and fuzz/property-tested parsers (packs, imports, updates), strict CRC and shape checks
on packs with rejection of malformed packs (previously loaded packs stay active; rejected packs are listed in
`status` as `pack_problems`), atomic writes, automatic backups, token-gated loopback MCP with a protected tool
surface (agents cannot change licence-relevant optional packs), zero telemetry, no retention of typed text.

**Known limitations (accurate as of this release).**
- `AutoCorrect.exe` is **not code-signed** (no signing certificate was available). Windows SmartScreen and some
  antivirus products may warn about an unsigned program that installs a keyboard hook. Verify the download against
  `SHA256SUMS.txt`. See `docs/SIGNING.md` for how to sign later.
- There is no hosted update server. Updates are manual (see `docs/UPDATING.md`); the signed-update client exists but
  is inert until you configure your own manifest URL and public key.
- Keyboard hooks, text injection, password-field detection and the settings window were exercised through Windows CI
  and unit tests only; see `docs/RELEASE_REPORT.md` for exactly what was and was not verified on a real desktop.
- Pack files on disk are integrity-checked (CRC) but not authenticated; anyone who can write to the portable folder
  can replace dictionaries. Keep the folder in a location only you can write to.
