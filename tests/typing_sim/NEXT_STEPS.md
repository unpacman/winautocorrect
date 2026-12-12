# Typing-sim correction fixes (2026-12-12, branch claude/project-thread-8qo45a)

Data: tests/typing_sim/pairs.tsv = every word of john's 8 real runs (typing-sim.7z), with the
intended previous word. Evals: `cargo test --release -p ac-dictpack --test typing_sim_eval -- --nocapture`
(`AC_SIM_DUMP=1` lists every miss with reason, validity, candidates) and the same through the
real AppService: `-p ac-service --test typing_sim_service`. Floors: EN >= 38%, HI >= 24%, FP <= 1%.

Findings
0. UPDATE (AHK thread, 2026-12-12): 7 of 9 live runs typed into Notepad++, where WinAutoCorrect
   is off by default (code-editor list, disable_in_ides=true); the fixes seen there match john's
   AutoCorrect.ahk (Pause does not disable hotstrings). So the live % mostly do not measure this
   engine. The AHK thread owns the live path (ac-os) and a clean live comparison on notepad.exe.
1. Offline the engine already fixed 33.8% EN / 18.7% HI of the slips, but live runs fixed only
   11.6% / 0.8%. So most live loss is in the keyboard/replace path, NOT the engine. Prime suspect:
   ac-os replacement guard aborts when the next key arrives before the fix (seq mismatch /
   max_decision_age_ms) -> fast typing loses fixes. Needs a Windows CI trace counting
   ReplacementAborted vs NoChange (windows-live.yml typing-sim step). NOT done yet.
2. Engine fixes done: first-two-letter swaps were never searched (shards keyed by first letter);
   extra doubled / neighbour-key letters were not counted as typing slips; capitalised swaps of
   common words (Cotnact, Nwe) were protected as proper nouns; a best-ranked swap now wins close
   calls (common English targets only; Hindi targets and rare words kept strict because the
   per-pack gate in shipped_packs.rs caught more Hinglish wrong fixes). Result offline:
   EN 39.6%, HI 24.9%, false changes 0.15%; Hinglish wrong-fix gate back to 23/2743 like main.
3. Remaining misses are mostly real-word errors (off/of, van/can, thee/the) and 2-letter words
   that are valid Hinglish (ni, si, ta) -> need sentence context, risky.
Next: (a) [AHK thread] live trace of aborts and relax the guard safely, (b) Hinglish-context rival filtering
(drop English-only rivals after a Hindi word), (c) re-run typing-sim.
(d) weak noisy English-colliding Hinglish spellings after an English word, one slip from a
top-200 English word (od->of, hav->have, oen->one, otu->out): fix in weak_word_decision.
