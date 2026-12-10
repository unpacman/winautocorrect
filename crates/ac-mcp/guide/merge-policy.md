# How agent changes merge with the user's existing setup

* **Additive by default.** Adding words/rules never removes or edits existing entries. Existing identical entries are skipped.
* **Existing wins on conflict.** A rule whose source already exists with a different replacement is reported as a conflict
  and NOT applied; the user's current rule stays. Tell the user and let them decide.
* **Settings are patched, not replaced.** Only keys you pass change; every other custom setting stays exactly as it is.
  The preview shows `before -> after` per key. Unknown or protected keys are rejected, never ignored silently.
* **Valid words are protected.** Rules that would shadow a valid dictionary word are rejected.
* **Dictionary updates are additive and signed.** They union new words/rules into the installed pack, never touch the user's
  personal layer, only retire entries the signed manifest explicitly lists, and keep the previous revision for one-step rollback.
* **Backups.** Before each real change a backup of settings + personal dictionaries + dictionary-update state is taken
  (label `mcp:<tool>`). The newest N are kept (default 4, user-configurable); older ones are deleted automatically.
* **Concurrency.** The background app reloads changed files within about a second; no restart is needed.
