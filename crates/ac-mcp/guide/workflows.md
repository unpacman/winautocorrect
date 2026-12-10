# Common workflows (follow these step by step)

Always start with `autocorrect_get_started` (or read `autocorrect://state/status`) so you know the current state.

## 1. Add the user's own words so they are never "corrected"
1. `autocorrect_check_text {text}` to confirm the word is actually being changed.
2. `autocorrect_add_words {words:[...]}` (keep_as_typed defaults to true). Names, brands, slang, jargon belong here.
3. Re-run `autocorrect_check_text` to confirm. Tell the user the returned `backup_id`.

## 2. Fix a wrong correction
1. `autocorrect_check_text` with the sentence. Note which rule/source produced the change.
2. If it is a typo-rule the user dislikes, add the word with `autocorrect_add_words` (this protects it).
3. Do NOT add a rule that maps the word to itself or edit built-in data.

## 3. Add a personal shortcut/typo rule
`autocorrect_add_rules {rules:[{from:"omw", to:"on my way"}]}`. Rules are additive. A rule is rejected if `from`
is a valid dictionary word (it would damage correct text) or conflicts with an existing rule - report that to the user.

## 4. Tune how aggressive correction is
1. `autocorrect_get_settings`. 2. `autocorrect_update_settings {changes:{aggressiveness:"conservative"}}` (preview).
3. Show the user the diff, and only after they agree call again with `apply:true`.

## 5. Update dictionaries (the ONLY workflow that uses the network)
1. Only when the user asks. 2. `autocorrect_update_dictionaries {}` returns a plan (source host, languages). If it says
updates are not configured, tell the user - never invent a URL or key. 3. With the user's go-ahead call with
`apply:true, confirm_network:true`. 4. Updates are signed, verified, additive and applied live; report the summary.
5. If anything looks wrong: `autocorrect_rollback_dictionary {language}`.

## 6. Reduce memory use / speed things up
`autocorrect_update_settings {changes:{"resources.auto_scale_down":true,"resources.memory_threshold_percent":75}}`
or `{"resources.load_full_dictionary_in_ram":true}` for speed. All off by default; preview first.

## 7. Undo what an agent did
`autocorrect_list_backups` then `autocorrect_restore_backup {backup_id, apply:true}`. A safety backup of the current
state is taken first, so a restore can itself be undone.
