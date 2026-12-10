# P1 - Data reconnaissance (paste everything below the line into Antigravity; project folder open)

---

You are the local data-acquisition partner for the Rust project **WinAutoCorrect**. The project engineer (a cloud assistant) cannot reach
Wikipedia or Hugging Face and will do ALL testing and judgement. Your job is to **investigate and collect exact, unmodified source material
and metadata**, and return it in a precise structure. Do NOT run any tests, do NOT edit any project files, do NOT decide licence questions:
quote what the sources say.

## Scope
Collect from four sources, verbatim, with revision identifiers:

### A. Wikipedia "For machines" misspellings list
1. Fetch the RAW wikitext of `Wikipedia:Lists_of_common_misspellings/For_machines`, e.g.
   `https://en.wikipedia.org/w/index.php?title=Wikipedia:Lists_of_common_misspellings/For_machines&action=raw`
   and save it unmodified as `wikipedia/page_raw.txt` (UTF-8).
2. Save the revision metadata from
   `https://en.wikipedia.org/w/api.php?action=query&prop=revisions&rvprop=ids|timestamp|user|comment&titles=Wikipedia:Lists_of_common_misspellings/For_machines&format=json`
   as `wikipedia/revision.json`.
3. Save the licence statement Wikipedia shows for text content (the page footer text, or `https://en.wikipedia.org/wiki/Wikipedia:Copyrights` first section) as `wikipedia/license_text.txt`.
4. Write `wikipedia/stats.txt`: total lines; number of lines containing `->`; number whose right side contains a comma; first 15 and last 15 entry lines.

### B. AI4Bharat Aksharantar (Hindi only)
1. `pip install huggingface_hub` if needed. Download ONLY the Hindi (`hin`) files of dataset `ai4bharat/Aksharantar` (all splits). Record the dataset **commit hash** (`HfApi().dataset_info('ai4bharat/Aksharantar').sha`).
2. Save the dataset card verbatim as `aksharantar/README_card.md`.
3. Save `aksharantar/file_list.txt` (file name, size in bytes, sha256) and `aksharantar/commit_hash.txt`.
4. Save `aksharantar/schema_samples.jsonl`: the first 5 raw records of EACH Hindi file, unmodified.
5. Do NOT copy the full data into the output; keep it where it was downloaded and write its absolute path in `aksharantar/data_location.txt`.

### C. AI4Bharat IndicCorp v2 (Hindi only)
1. Download ONLY the Hindi text of `ai4bharat/IndicCorpV2` (a sample is enough if the full file is huge: the first 2,000,000 lines; say which you used). Record the **commit hash**.
2. Save the dataset card verbatim as `indiccorp/README_card.md`, and extract into `indiccorp/license_quote.txt` the exact sentence(s) that state the licence.
3. Save `indiccorp/file_list.txt` (name, size, sha256 of what you downloaded), `indiccorp/commit_hash.txt`, and `indiccorp/hi_first_30_lines.txt` (raw).
4. Write the absolute path of the text file you will use in `indiccorp/data_location.txt`. Do not copy the full text into the output.

### D. Run the provided source-report tool
From the project folder run exactly:
`python scripts/ingest_hinglish_corpora.py --aksharantar <your hin files> --indiccorp <your text file> --report-sources`
Save its complete stdout as `aksharantar/sources_report.txt`. If it errors (for example because the real field names differ from
`native word` / `english word` / `source` / `score`), save the full traceback to `aksharantar/script_error.txt` and **do not fix the script**: describe
the real schema in the report instead.

## Self-checks (completeness only; NOT tests)
Before packaging, confirm and state in the report: every file listed above exists and is non-empty; every sha256 in the lists was computed after the download finished;
no file was edited by you; sizes of `page_raw.txt` and the dataset cards look complete (not truncated: say their line counts).

## Output
Create the folder `p1_output/` with exactly the structure above, zip it as `p1_output.zip` (keep it under ~25 MB; the large data stays on disk), and ALSO paste in the chat a `report.md` with these sections, in order:
1. **What I did** (commands, versions: python, huggingface_hub). 2. **Revisions** (Wikipedia revid + timestamp; both HF commit hashes). 3. **Files delivered** (table: path | bytes | sha256).
4. **Schema findings** (exact field names and one example record per Aksharantar file). 5. **Licence statements, quoted verbatim** (Wikipedia, Aksharantar card, IndicCorp card) with the file each came from.
6. **sources_report.txt content** pasted in full. 7. **Anything surprising or inconsistent** (e.g. different licences in different places, missing files, field differences). 8. **What I could not do and why.**
Do not summarise away details: the engineer needs the exact text.
