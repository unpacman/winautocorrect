#!/usr/bin/env python3
"""Generates LICENSES/DEPENDENCY_LICENSES.md from `cargo metadata` for the shipping Windows
targets and FAILS (exit 1) if any third-party crate carries a licence outside the allow-list
without an explicit, documented election. Run from the repo root: python scripts/gen_license_report.py
Needs cargo on PATH. Complements (does not replace) `cargo deny check licenses`."""
import collections, json, subprocess, sys

TARGET = sys.argv[1] if len(sys.argv) > 1 else "x86_64-pc-windows-msvc"
ALLOWED = {"MIT", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "ISC", "Zlib", "Unlicense",
           "0BSD", "Unicode-3.0", "OFL-1.1", "Ubuntu-font-1.0",
           # Permissive data licence of the Mozilla CA root bundle (webpki-roots, via ureq/rustls);
           # no copyleft; its text must ship in THIRD_PARTY_NOTICES.
           "CDLA-Permissive-2.0"}
# crate -> (SPDX expr seen, elected licence, reason). Anything else non-allowed fails the check.
ELECTIONS = {"self_cell": ("Apache-2.0 OR GPL-2.0-only", "Apache-2.0",
                           "dual licence; Apache-2.0 elected so GPL never applies")}
FONT_NOTE = {
    "webpki-roots": "Mozilla CA root certificates under CDLA-Permissive-2.0 (permissive data licence); "
                    "used only by the optional dictionary-update HTTPS transport","epaint_default_fonts": "bundles fonts under OFL-1.1 and the Ubuntu Font Licence 1.0; "
             "full texts must ship in THIRD_PARTY_NOTICES"}

def tokens(expr):
    for t in expr.replace("(", " ").replace(")", " ").replace("/", " OR ").split():
        if t not in ("OR", "AND", "WITH"):
            yield t

def ok(expr):
    # An OR expression is fine if at least one alternative is fully allowed.
    for alt in expr.replace("(", "").replace(")", "").replace("/", " OR ").split(" OR "):
        if all(t in ALLOWED for t in tokens(alt) if t != "AND"):
            return True
    return False

m = json.loads(subprocess.check_output(
    ["cargo", "metadata", "--format-version", "1", "--filter-platform", TARGET],
    stderr=subprocess.DEVNULL))
ids = {p["id"]: p for p in m["packages"]}
ws = set(m["workspace_members"])
rows, bad = [], []
for n in m["resolve"]["nodes"]:
    if n["id"] in ws:
        continue
    p = ids[n["id"]]
    lic = p.get("license") or "UNKNOWN"
    name = p["name"]
    if name in ELECTIONS:
        pass
    elif not ok(lic):
        bad.append((name, p["version"], lic))
    rows.append((name, p["version"], lic, p.get("repository") or ""))
rows.sort()
by = collections.Counter(r[2] for r in rows)
out = ["# Third-party dependency licences (generated)\n",
       f"Target: `{TARGET}` - {len(rows)} crates (includes build/dev-only crates). "
       "Regenerate with `python scripts/gen_license_report.py`.\n",
       "## Summary\n"] + [f"- {c} x {l}" for l, c in by.most_common()]
out += ["\n## Elections / notes\n"]
for k, (seen, el, why) in ELECTIONS.items():
    out.append(f"- **{k}**: `{seen}` -> **{el}** ({why})")
for k, why in FONT_NOTE.items():
    out.append(f"- **{k}**: {why}")
out += ["\n## All crates\n", "| crate | version | licence | repository |", "|---|---|---|---|"]
out += [f"| {n} | {v} | {l} | {r} |" for n, v, l, r in rows]
open("LICENSES/DEPENDENCY_LICENSES.md", "w", encoding="utf-8").write("\n".join(out) + "\n")
print(f"wrote LICENSES/DEPENDENCY_LICENSES.md ({len(rows)} crates)")
if bad:
    print("NON-ALLOWED LICENCES (need review):")
    for b in bad:
        print("  ", *b)
    sys.exit(1)
