# Optional pack `en-US-msp` - Wikipedia community typo data: attribution and licence

`Dictionaries/Optional/en-US-msp.acpack` and the plain-text files in `Dictionaries/Optional/en-US-msp/` are **optional (on by default, can be switched off on its own), and a
separate work** from the WinAutoCorrect program and its default dictionaries. They contain correction pairs derived from English Wikipedia pages
written by **Wikipedia contributors**, licensed under the **Creative Commons Attribution-ShareAlike 4.0 International** licence
(https://creativecommons.org/licenses/by-sa/4.0/):

* Wikipedia:Lists of common misspellings/For machines - https://en.wikipedia.org/wiki/Wikipedia:Lists_of_common_misspellings/For_machines
* Wikipedia:AutoWikiBrowser/Typos (RegExTypoFix) - https://en.wikipedia.org/wiki/Wikipedia:AutoWikiBrowser/Typos  (compiled only when it has been fetched with `scripts/wikipedia_typos.py fetch`; see MANIFEST.json for which sources and which revision ids are inside the shipped pack)

Exact revision ids, fetch dates, hashes, the list of changes (filtering/compilation) and build statistics: `Dictionaries/Optional/en-US-msp/ATTRIBUTION.md` and `MANIFEST.json`.
Data schema and rebuild instructions: `Dictionaries/Optional/en-US-msp/README_DATA.md`. Every shipped rule is readable as plain text in `en-US-msp.tsv`.

Share-alike scope: the pack and its text exports, and adaptations of their contents, remain under CC BY-SA 4.0 and may be freely extracted, reused and redistributed under that
licence. The WinAutoCorrect program code (MIT OR Apache-2.0) contains none of this data: it only reads the data file at run time. The default dictionaries are separate works shipped
alongside it ("aggregation") and are not affected. If you redistribute the data, keep this notice, the attribution file and the licence link.
You can disable or delete the pack at any time; nothing else depends on it.
