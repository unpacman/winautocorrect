#!/usr/bin/env bash
# Recreates the Rust build environment in a FRESH Claude sandbox (Ubuntu, root, no rustup access).
# Everything comes from hosts that are reachable there: conda.anaconda.org, archive.ubuntu.com, pypi.org, crates.io.
#   bash scripts/sandbox_setup.sh            # installs to /tmp/rustenv (override with ENVDIR=...)
#   export PATH=/tmp/rustenv/bin:$PATH CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc
# Takes a few minutes and ~2.5 GB. Idempotent.
set -euo pipefail
ENVDIR="${ENVDIR:-/tmp/rustenv}"
WORK="${WORK:-/tmp/work_setup}"
export MAMBA_ROOT_PREFIX="${MAMBA_ROOT_PREFIX:-/tmp/mamba}"
mkdir -p "$WORK"; cd "$WORK"

echo "[1/4] micromamba"
if [ ! -x "$WORK/mm/bin/micromamba" ]; then
  python3 - <<'PY'
import bz2, json, urllib.request, tarfile, io, os
base = "https://conda.anaconda.org/conda-forge/linux-64/"
d = json.loads(bz2.open(urllib.request.urlopen(base + "repodata.json.bz2", timeout=120)).read())
pk = {**d["packages"], **d.get("packages.conda", {})}
cands = [(v.get("timestamp", 0), k) for k, v in pk.items() if v["name"] == "micromamba" and k.endswith(".tar.bz2")]
name = max(cands)[1]
print("micromamba package:", name)
data = urllib.request.urlopen(base + name, timeout=300).read()
os.makedirs("mm", exist_ok=True)
tarfile.open(fileobj=io.BytesIO(data), mode="r:bz2").extractall("mm")
PY
fi

echo "[2/4] Rust toolchain (+ Windows std libraries) from conda-forge"
if [ ! -x "$ENVDIR/bin/rustc" ]; then
  "$WORK/mm/bin/micromamba" create -y -q -p "$ENVDIR" -c conda-forge rust
fi
"$WORK/mm/bin/micromamba" install -y -q -p "$ENVDIR" -c conda-forge \
  rust-std-x86_64-pc-windows-gnu rust-std-x86_64-pc-windows-msvc || \
  echo "WARNING: could not install a Windows rust-std (version mismatch?); Windows cross-checks will fail"

echo "[3/4] mingw-w64 (links/compiles C for the windows-gnu target)"
if ! command -v x86_64-w64-mingw32-gcc >/dev/null 2>&1; then
  (apt-get install -y -qq gcc-mingw-w64-x86-64 binutils-mingw-w64-x86-64 >/dev/null 2>&1) || \
  (apt-get update -qq >/dev/null 2>&1 && apt-get install -y -qq gcc-mingw-w64-x86-64 binutils-mingw-w64-x86-64 >/dev/null 2>&1) || \
  echo "WARNING: mingw install failed"
fi

echo "[4/4] Python helpers + 7-Zip (to open claude_packages.7z)"
pip install --break-system-packages -q cryptography py7zr >/dev/null 2>&1 || echo "WARNING: pip install cryptography/py7zr failed"
if ! command -v 7z >/dev/null 2>&1; then
  (apt-get install -y -qq p7zip-full >/dev/null 2>&1) || (apt-get update -qq >/dev/null 2>&1 && apt-get install -y -qq p7zip-full >/dev/null 2>&1) || echo "WARNING: p7zip-full install failed (py7zr still works)"
fi

echo "---- versions ----"
# cargo finds cargo-clippy / cargo-fmt only if the env bin dir is on PATH
export PATH="$ENVDIR/bin:$PATH"
rustc --version || true; cargo --version || true; cargo clippy --version || echo "WARNING: clippy missing"; cargo fmt --version || echo "WARNING: rustfmt missing"
ls "$ENVDIR/lib/rustlib" | tr '\n' ' '; echo
command -v x86_64-w64-mingw32-gcc || true
echo "Now run:  export PATH=$ENVDIR/bin:\$PATH CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc"
echo "Disk: $(df -h /tmp | tail -1 | awk '{print $4" free"}')  (delete target/ dirs if a build fails with 'No space left on device')"
