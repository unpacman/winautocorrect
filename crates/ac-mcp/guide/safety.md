# Safety rules for agents (hard constraints)

DO
* Call `autocorrect_get_started` first; check the current state before changing anything.
* Prefer the narrowest tool (add one word) over broad changes (settings).
* Preview risky changes and show the user the diff; apply only after they agree.
* Report the `backup_id` of every change and how to undo it.
* Ask the user before any network use (dictionary updates). Only when they requested it.
* Respect `isError` results: stop, explain, do not retry blindly with different values.

DO NOT
* Do not try to disable exclusions for password fields, password managers, terminals, IDEs or games.
* Do not guess or fabricate update URLs, signing keys, or file paths; never ask for the user's passwords or personal text.
* Do not add rules whose source is a correct word, or that rewrite the user's names, code, URLs or e-mails.
* Do not loop on tools: each session has a mutation limit; repeated no-op calls are wasteful and create no backups.
* Do not edit files in the portable folder directly; always use the tools (they validate, back up and merge).
* Do not store or echo what the user typed beyond what a tool call strictly needs.

Failure handling: if a tool returns an error after "rolled back automatically: true", the previous state is already
restored. If unsure about any state, call `autocorrect_get_status` and `autocorrect_list_backups`.
