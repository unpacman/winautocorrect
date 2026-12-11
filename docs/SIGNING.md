# Code signing (not done for this release)

No signing certificate or key was supplied, so **no binary in this release is signed** and none should be described
as signed. Everything else needed is ready.

To sign later (you need a code-signing certificate from a CA, or an Azure Trusted Signing account):
1. Build: `cargo build --release -p ac-app` (output `target\release\AutoCorrect.exe`).
2. Sign with the Windows SDK: `signtool sign /fd SHA256 /tr <timestamp-url> /td SHA256 /a target\release\AutoCorrect.exe`
   (or `/f cert.pfx /p <password>`; never commit the certificate or password).
3. Verify: `signtool verify /pa /v target\release\AutoCorrect.exe`.
4. Re-run `python scripts\package_release.py --exe target\release\AutoCorrect.exe --version <ver>` so `SHA256SUMS.txt` covers the signed exe.

Dictionary-update signing (Ed25519) is separate and documented in `docs/PUBLISHING_UPDATES.md`.
Until you sign, rely on `SHA256SUMS.txt` and build from source if in doubt.
