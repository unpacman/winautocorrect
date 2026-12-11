# Updating WinAutoCorrect (no update server)

There is no dedicated update host, and the app never checks for updates on its own unless you enable it.

## Manual update (recommended)
1. Close AutoCorrect (tray icon -> Exit).
2. Make a backup: Settings -> Backups -> Create backup (or copy the whole portable folder).
3. Download the new `WinAutoCorrect-<version>-portable.zip`, check it: `Get-FileHash <zip> -Algorithm SHA256` against `SHA256SUMS.txt`.
4. Extract it to a NEW folder, then copy your `Config\`, `Dictionaries\User\` and `Backups\` folders from the old folder into it.
   (Settings and personal dictionaries are plain files; newer versions migrate older settings automatically.)
5. Start the new `AutoCorrect.exe`. Keep the old folder until you are satisfied.
Rollback: close the app and start the old folder's exe.

## Optional signed dictionary updates (only if you host your own manifest)
Dictionary packs can be updated from any HTTPS location you control, e.g. GitHub Releases or Pages of your own repository:
publish with `scripts/publish_update.py` (see `docs/PUBLISHING_UPDATES.md`), then
`AutoCorrect update-config --url <manifest url> --key <public key>` and `AutoCorrect update`.
Without a configured URL and trusted key, the client refuses to update, by design.
