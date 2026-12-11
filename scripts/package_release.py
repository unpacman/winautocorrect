#!/usr/bin/env python3
"""Assembles the portable release folder + zip. Usage:
    python scripts/package_release.py --exe target/release/AutoCorrect.exe --version 0.1.0 [--out dist]

Layout:   WinAutoCorrect-<ver>-portable/
            AutoCorrect.exe  START_HERE.txt  README.md  SHA256SUMS.txt
            Dictionaries/Languages/*.acpack (+ ui/)   Dictionaries/Optional/*.acpack
            LICENSES/ (all notices + optional/)       docs/
Gates (the script refuses to package if any fails):
  * core packs exist and carry a permissive licence string (no SA / NC / GPL);
  * every optional pack has a licence notice file under LICENSES/optional/ and its code differs from core codes;
  * no private signing key or verify_logs are included.
"""
import argparse, hashlib, shutil, struct, sys, json, zlib, zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BAD_CORE = ("-SA", "-NC", "GPL", "SHARE")


DOCS_ALLOWLIST = [
    "UserGuide.md", "QuickStart.md", "INSTALL.md", "UPDATING.md", "SIGNING.md", "PUBLISHING_UPDATES.md", "MCP.md",
    "DATA_SOURCES.md", "AUTOHOTKEY.md", "ARCHITECTURE.md", "WINDOWS_TEST_CHECKLIST.md", "LIVE_TEST_GUIDE.md", "RELEASE_REPORT.md", "reports",
]

def pack_meta(path: Path) -> dict:
    with path.open("rb") as f:
        h = f.read(40)
        magic, _v, _c, _fl, _lang, meta_len, _n, crc = struct.unpack("<8sHBB16sIII", h)
        if not magic.startswith(b"ACPK1") or (zlib.crc32(h[:36]) & 0xFFFFFFFF) != crc:
            raise SystemExit(f"{path}: not a valid pack")
        return json.loads(zlib.decompress(f.read(meta_len)).decode("utf-8"))


def sha(p: Path) -> str:
    return hashlib.sha256(p.read_bytes()).hexdigest()


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--exe", type=Path, required=True)
    ap.add_argument("--version", required=True)
    ap.add_argument("--out", type=Path, default=ROOT / "dist")
    ap.add_argument("--optional-dir", type=Path, default=ROOT / "dist" / "optional")
    a = ap.parse_args(argv)
    if not a.exe.is_file():
        raise SystemExit(f"executable not found: {a.exe}")

    core_dir = ROOT / "Dictionaries" / "Languages"
    core = sorted(core_dir.glob("*.acpack"))
    if not core:
        raise SystemExit("no core packs: run python scripts/build_dictpacks.py first")
    core_codes = set()
    for p in core:
        m = pack_meta(p)
        core_codes.add(m["language_code"])
        if any(b in m["license"].upper() for b in BAD_CORE):
            raise SystemExit(f"core pack {p.name} has a non-permissive licence: {m['license']}")
        if m["language_code"] != p.stem:
            raise SystemExit(f"core pack {p.name}: code/file name mismatch")

    optional = sorted(a.optional_dir.glob("*.acpack")) if a.optional_dir.is_dir() else []
    for p in optional:
        m = pack_meta(p)
        if m["language_code"] != p.stem or p.stem in core_codes:
            raise SystemExit(f"optional pack {p.name}: code must equal file name and differ from core codes")
        notices = list((ROOT / "LICENSES" / "optional").glob("*"))
        if not notices:
            raise SystemExit("optional packs require a notice file in LICENSES/optional/")
        if str(m.get("license", "")).upper().startswith("CC-BY-SA"):
            # ShareAlike data must travel with plain-text data files, attribution and source revisions (reusable by anyone).
            data_dir = a.optional_dir / p.stem
            for need in ("ATTRIBUTION.md", "MANIFEST.json", "README_DATA.md"):
                if not (data_dir / need).is_file():
                    raise SystemExit(f"optional pack {p.name} is CC BY-SA: {data_dir / need} is required (run scripts/wikipedia_typos.py build)")

    name = f"WinAutoCorrect-{a.version}-portable"
    dest = a.out / name
    if dest.exists():
        shutil.rmtree(dest)
    (dest / "Dictionaries" / "Languages").mkdir(parents=True)
    shutil.copy2(a.exe, dest / "AutoCorrect.exe")
    for p in core:
        shutil.copy2(p, dest / "Dictionaries" / "Languages" / p.name)
    ui = core_dir / "ui"
    if ui.is_dir():
        shutil.copytree(ui, dest / "Dictionaries" / "Languages" / "ui")
    if optional:
        (dest / "Dictionaries" / "Optional").mkdir()
        for p in optional:
            shutil.copy2(p, dest / "Dictionaries" / "Optional" / p.name)
            data_dir = a.optional_dir / p.stem
            if data_dir.is_dir():
                shutil.copytree(data_dir, dest / "Dictionaries" / "Optional" / p.stem)
    shutil.copytree(ROOT / "LICENSES", dest / "LICENSES")
    for name_ in ("LICENSE-MIT", "LICENSE-APACHE", "NOTICE"):
        shutil.copy2(ROOT / name_, dest / name_)
    # Optional AutoHotkey v2 library and examples (plain text; inert unless the user enables the integration).
    if (ROOT / "integrations" / "ahk").is_dir():
        shutil.copytree(ROOT / "integrations" / "ahk", dest / "integrations" / "ahk")
    # User-facing documentation only: development handoffs, conversation logs and agent prompts are not shipped.
    (dest / "docs").mkdir()
    for name_ in DOCS_ALLOWLIST:
        src = ROOT / "docs" / name_
        if src.is_dir():
            shutil.copytree(src, dest / "docs" / name_)
        elif src.is_file():
            shutil.copy2(src, dest / "docs" / name_)
    if (ROOT / "SECURITY.md").is_file():
        shutil.copy2(ROOT / "SECURITY.md", dest / "SECURITY.md")
    shutil.copy2(ROOT / "README.md", dest / "README.md")
    (dest / "START_HERE.txt").write_text(
        "WinAutoCorrect (portable)\n\n"
        "1. Keep this folder together. Double-click AutoCorrect.exe: a tray icon appears and autocorrect is active.\n"
        "2. Right-click the tray icon for options, or run:  AutoCorrect.exe settings\n"
        "3. Command line help:  AutoCorrect.exe --help\n"
        "4. Full guide: docs\\UserGuide.md   Install & verify: docs\\INSTALL.md\n"
        "Nothing uses the network unless you run 'AutoCorrect.exe update' or enable the monthly check.\n"
        "Dictionaries: English and Hinglish packs are all ON by default. See or switch any of them off:\n"
        "   AutoCorrect.exe packs list    (or Settings > Languages)\n", encoding="utf-8")
    for bad in list(dest.rglob("update_private*")) + list(dest.rglob("verify_logs")):
        raise SystemExit(f"refusing to package sensitive path: {bad}")
    lines = [f"{sha(p)}  {p.relative_to(dest).as_posix()}" for p in sorted(dest.rglob("*")) if p.is_file()]
    (dest / "SHA256SUMS.txt").write_text("\n".join(lines) + "\n", encoding="utf-8")
    zpath = a.out / f"{name}.zip"
    with zipfile.ZipFile(zpath, "w", zipfile.ZIP_DEFLATED) as z:
        for p in sorted(dest.rglob("*")):
            if p.is_file():
                z.write(p, Path(name) / p.relative_to(dest))
    print(json.dumps({"folder": str(dest), "zip": str(zpath), "files": len(lines), "core_packs": [p.name for p in core], "optional_packs": [p.name for p in optional], "zip_sha256": sha(zpath)}, indent=1))
    return 0


if __name__ == "__main__":
    sys.exit(main())
