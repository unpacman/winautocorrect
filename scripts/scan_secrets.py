#!/usr/bin/env python3
"""Scans the project tree for secret-looking strings before you share/zip/commit it.
   python scripts/scan_secrets.py [path]     -> exit 1 if anything suspicious is found (values are masked in the output).
Known-safe public test material is allow-listed explicitly below."""
import re, sys, math
from pathlib import Path

ROOT = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parent.parent
SKIP_DIRS = {"target", ".git", "dist", "evidence", "verify_logs", "node_modules", "__pycache__"}
SKIP_SUFFIX = {".acpack", ".zip", ".png", ".ico", ".exe", ".dll", ".lock"}
ALLOW_FILES = {"crates/ac-update/tests/fixtures/update_public.b64", "crates/ac-update/tests/fixtures/manifest.json.sig", "SHA256SUMS.txt"}
PATTERNS = {
    "github token": re.compile(r"\b(ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{30,}\b|github_pat_[A-Za-z0-9_]{40,}"),
    "huggingface token": re.compile(r"\bhf_[A-Za-z0-9]{30,}\b"),
    "OpenAI/Anthropic-style key": re.compile(r"\bsk-(ant-)?[A-Za-z0-9_\-]{20,}\b"),
    "AWS access key": re.compile(r"\bAKIA[0-9A-Z]{16}\b"),
    "Slack token": re.compile(r"\bxox[abprs]-[A-Za-z0-9-]{10,}\b"),
    "Google API key": re.compile(r"\bAIza[0-9A-Za-z_\-]{35}\b"),
    "private key block": re.compile(r"-----BEGIN [A-Z ]*PRIVATE KEY-----"),
    "bearer token": re.compile(r"\bBearer\s+[A-Za-z0-9._\-]{20,}"),
    "assigned secret": re.compile(r"(?i)\b(api[_-]?key|secret|token|passwd|password)\b\s*[:=]\s*[\"']?[A-Za-z0-9+/_\-]{24,}"),
}
def entropy(s):
    from collections import Counter
    c = Counter(s); n = len(s)
    return -sum(v / n * math.log2(v / n) for v in c.values())
HIGH = re.compile(r"\b[A-Za-z0-9+/_\-]{40,}={0,2}\b")
found = []
for p in sorted(ROOT.rglob("*")):
    if not p.is_file() or any(part in SKIP_DIRS for part in p.parts) or p.suffix in SKIP_SUFFIX:
        continue
    rel = p.relative_to(ROOT).as_posix()
    if rel in ALLOW_FILES or p.stat().st_size > 5_000_000:
        continue
    try:
        text = p.read_text(encoding="utf-8")
    except Exception:
        continue
    for i, line in enumerate(text.splitlines(), 1):
        for name, rx in PATTERNS.items():
            m = rx.search(line)
            if m:
                found.append((rel, i, name, m.group(0)[:6] + "..."))
        for m in HIGH.finditer(line):
            tok = m.group(0)
            ctx = line[max(0, m.start() - 12): m.end() + 1]
            is_url_or_path = "://" in ctx or "github.com" in ctx or tok.count("/") >= 2 or tok.startswith(("LICENSES", "docs/", "crates/", "scripts/"))
            if entropy(tok) > 4.3 and not re.fullmatch(r"[0-9a-f]{40,}", tok) and not is_url_or_path:
                found.append((rel, i, "high-entropy string (review)", tok[:6] + f"...({len(tok)} chars)"))
for f in found:
    print("%s:%d  %s  %s" % f)
print(f"{len(found)} suspicious item(s)")
sys.exit(1 if found else 0)
