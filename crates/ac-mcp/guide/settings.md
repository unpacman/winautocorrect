# Settings reference

Keys editable through `autocorrect_update_settings` (dotted names; patch semantics - only the keys you pass change):

| key | type / range | default | meaning |
|---|---|---|---|
| `enabled` | bool | true | master switch for autocorrect |
| `aggressiveness` | conservative / balanced / aggressive | balanced | threshold + margin preset (see overview) |
| `suggestions_enabled` | bool | false | optional suggestions (silent autocorrect stays the default) |
| `resources.load_full_dictionary_in_ram` | bool | false | keep every dictionary shard decoded in RAM (about 3.5 MB per full English pack) |
| `resources.auto_scale_down` | bool | false | shrink dictionary caches under memory pressure; restores automatically |
| `resources.memory_threshold_percent` | 30-95 | 75 | system memory use that triggers scale-down |
| `resources.min_cache_kib` | 64-65536 | 512 | smallest cache per language when scaled down |
| `learning.learn_from_undo` | bool | false | keep a spelling after the user undoes its correction N times |
| `learning.undo_learn_threshold` | 2-10 | 2 | undos before a spelling is kept |
| `learning.usage_statistics` | bool | false | local number-only counters (no text) |
| `updates.auto_update_enabled` | bool | false | optional monthly dictionary check while idle |
| `updates.check_interval_days` | 7-90 | 30 | days between automatic checks |
| `mcp.backups_to_keep` | 1-50 | 4 | rolling backups kept for MCP changes |

NOT editable through MCP (by design): password/sensitive-app exclusions and per-app compatibility rules, dictionary packs and languages (`disabled_packs`, `disabled_languages`; some are licence-bearing), network or
update-source settings (`updates.manifest_url`, trusted keys), optional community dictionary packs (they carry their own licences; the user decides),, startup/portable settings, diagnostics. If the user wants
these changed, tell them to use the Settings window or CLI themselves.
