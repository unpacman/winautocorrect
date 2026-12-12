# Typing-sim correction fixes (2026-12-12, branch claude/project-thread-8qo45a)

Data: tests/typing_sim/pairs.tsv = every word of john's 8 real runs (typing-sim.7z), with the
intended previous word. Evals: `cargo test --release -p ac-dictpack --test typing_sim_eval -- --nocapture`
(`AC_SIM_DUMP=1` lists every miss with reason, validity, candidates) and the same through the
real AppService: `-p ac-service --test typing_sim_service`. Floors: EN >= 39%, HI >= 25%, FP <= 1%.

Findings
1. Offline the engine already fixed 33.8% EN / 18.7% HI of the slips, but live runs fixed only
   11.6% / 0.8%. So most live loss is in the keyboard/replace path, NOT the engine. Prime suspect:
   ac-os replacement guard aborts when the next key arrives before the fix (seq mismatch /
   max_decision_age_ms) -> fast typing loses fixes. Needs a Windows CI trace counting
   ReplacementAborted vs NoChange (windows-live.yml typing-sim step). NOT done yet.
2. Engine fixes done: first-two-letter swaps were never searched (shards keyed by first letter);
   extra doubled / neighbour-key letters were not counted as typing slips; capitalised swaps of
   common words (Cotnact, Nwe) were protected as proper nouns; a best-ranked swap now wins close
   calls (stricter for Hindi targets). Result offline: EN 41.3%, HI 27.3%, false changes 0.15%.
3. Remaining misses are mostly real-word errors (off/of, van/can, thee/the) and 2-letter words
   that are valid Hinglish (ni, si, ta) -> need sentence context, risky.
Next: (a) live trace of aborts and relax the guard safely, (b) Hinglish-context rival filtering
(drop English-only rivals after a Hindi word), (c) re-run typing-sim.
