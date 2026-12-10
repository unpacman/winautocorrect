# Using WinAutoCorrect with AI agents (MCP)

The app includes a standards-based [Model Context Protocol](https://modelcontextprotocol.io) server. Connect it once and
your agent **automatically learns** how the app works, the available presets, the safe workflows, and what it must never do.

## Connect (about a minute)
1. Run `AutoCorrect mcp config` (or open Settings -> AI / MCP -> *Copy client configuration*).
2. Paste the JSON into your AI client's MCP settings (Claude Desktop, Cursor, VS Code, Claude Code, ...). Formats differ slightly
   per client - check your client's documentation. The server command is: `AutoCorrect.exe mcp serve` (stdio).
3. Ask your agent: *"What can you do with WinAutoCorrect?"* It reads the built-in guide and explains.

## What the agent receives automatically
* Server **instructions** on connect (both the classic `initialize` handshake and the 2026-07-28 stateless `server/discover`).
* **Resources**: `autocorrect://guide/overview | workflows | settings | safety | merge-policy`, plus live `state/status`, `state/backups`.
* **Prompts** (one-click workflows): first_time_setup, update_dictionaries, add_my_vocabulary, stop_a_wrong_correction,
  tune_aggressiveness, reduce_memory_use, undo_recent_changes.
* **Tools** (13): read-only (get_started, get_status, get_settings, check_text, list_personal_dictionary, list_backups) and
  changing (add_words, remove_words, add_rules, update_settings, update_dictionaries, rollback_dictionary, restore_backup).

## Safety model
| Guarantee | How |
|---|---|
| Backup before every change | `mcp:<tool>` backup of settings + personal dictionaries + update state; fails closed if the backup fails |
| Rolling retention, default **4** | newest N kept, oldest deleted automatically; change with `AutoCorrect backup keep-mcp <n>` or the Backups panel; ordinary rotation can never evict them |
| One-click undo | Settings -> Backups & Restore -> Restore, or `autocorrect_restore_backup`; a safety backup is taken first |
| Preview first for risky changes | settings, network updates, restores default to `apply:false` and show a diff |
| Additive merging | existing words/rules are never overwritten; conflicts are reported; settings are patched key-by-key |
| Automatic undo on failure | a failed apply restores the backup (`rolled_back_automatically`) |
| No-op calls cost nothing | nothing to change -> no backup, so loops cannot evict real backups |
| Protected areas | exclusions for password fields/sensitive apps, update source/keys, optional (licence-bearing) packs, startup and diagnostics are not editable via MCP |
| Network only on request | `update_dictionaries` needs `apply:true` **and** `confirm_network:true` |
| Runaway protection | 100 changing calls per session; 512 KiB message limit |

## Notes
* The server is a separate short-lived process using the same portable folder; the background app picks up changes within ~1 s.
* Protocol: JSON-RPC 2.0 over stdio, versions 2024-11-05 ... 2025-11-25 (with `initialize`) and 2026-07-28 (stateless). The exact
  field names of the 2026 `server/discover` result were taken from the changelog summary, not the full schema: verify against
  `schema.ts` when targeting that revision strictly.
* Advanced: `AutoCorrect mcp start` still offers the older one-shot local TCP listener with a session token.
