# john's real-PC runs, 2026-12-12 (8 scorable runs, ~3 h, 6063 words; one run had an empty _actual)
Scored with `typing-sim score` (results_summary.txt). Fixed only 6.4% of 1218 mistakes
(English 11.6%, Hinglish 0.8%); false changes 0.2%. Easy misses: whloe, laon, decemebr, lnly, bikr.
The CI trace for similar misses showed engine outcome `NoChange` (not a typing/hook problem).
Next (fix thread, on main, never merge this branch): build an offline eval that feeds every
(typed -> target, previous word) pair from these run_*_details.json files through the ac-core
engine at the default level, find why easy one-edit typos return NoChange (confidence threshold?
Hinglish pack collisions? context?), fix, gate in CI, then re-run typing-sim.
