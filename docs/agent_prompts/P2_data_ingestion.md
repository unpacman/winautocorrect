> **Status: possibly superseded.** Antigravity already produced processed data after P1 (see docs/HANDOFF_NEW_CONVERSATION.md). The engineer decides after auditing it whether this prompt is still needed.

# P2 - Data ingestion (TEMPLATE: the engineer fills the bracketed parts after reading your P1 output)

> You will receive the final version of this prompt from the engineer after P1. It will contain the exact allow-list and file paths. The structure below is fixed so you know what to expect.

---

You are the local data-production partner for **WinAutoCorrect**. Do NOT run tests and do NOT edit Rust or any file other than creating the outputs named here. The engineer tests everything.

## Task
1. Using the files from P1 (paths in `aksharantar/data_location.txt` and `indiccorp/data_location.txt`), run **exactly**:
   `python scripts/ingest_hinglish_corpora.py --aksharantar [FILES] --indiccorp [FILE] --max-lines 2000000 --allow-source [ALLOW-LIST FROM ENGINEER] --min-freq 3 --top-k 60000 --aksharantar-revision [HASH] --indiccorp-revision [HASH] --out p2_output/variants_aksharantar_indiccorp.tsv`
2. Build the optional Wikipedia pack from the P1 page (CC BY-SA, optional, off by default):
   `python scripts/ingest_wikipedia_misspellings.py --input p1_output/wikipedia/page_raw.txt --revision [REVID] --out-dir p2_output/optional`
   (Run it from the project folder; it writes `datasets_optional/en-US-msp/source.json` and `p2_output/optional/en-US-msp.acpack`.) Copy `datasets_optional/en-US-msp/source.json` into `p2_output/` too.
3. Save the complete stdout/stderr of both commands to `p2_output/ingest_log.txt` and `p2_output/wikipedia_log.txt`.
4. Collect samples for review: `p2_output/samples/tsv_first_60_lines.txt`, `tsv_random_60_lines.txt` (seeded `random.seed(7)`), `tsv_line_count.txt`, `wikipedia_rules_first_60.txt`, `wikipedia_rules_random_60.txt`.

## Self-checks (completeness only)
State in the report: the output files exist and are non-empty; the TSV contains no Devanagari characters (count the lines that match the range U+0900-U+097F; expect 0 in data rows); line counts; sha256 of each deliverable.

## Output
`p2_output/` zipped as `p2_output.zip`, plus a pasted `report.md`: 1. Commands exactly as run. 2. Script stdout (full). 3. File table (path | bytes | sha256). 4. Counts (TSV rows, optional pack rules). 5. Any warnings, errors or deviations from the command above. 6. What you could not do.
