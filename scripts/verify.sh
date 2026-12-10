#!/usr/bin/env bash
# Compile/test gate (M2+) (Linux/macOS/WSL/Git-Bash). Run from anywhere; it cd's to the repo root.
# On Windows, prefer scripts/verify.ps1 (it compiles the real Win32 code paths; WSL does not).
set -u
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
LOG="$ROOT/verify_logs"
rm -rf "$LOG"; mkdir -p "$LOG"
n=0; fail=0; : > "$LOG/SUMMARY.txt"

step() { # name cmd...
  n=$((n+1)); local id; id=$(printf '%02d_%s' "$n" "$1"); shift
  echo "[$id] $*"
  local start=$SECONDS
  "$@" >"$LOG/$id.log" 2>&1; local code=$?
  local st=PASS; [ $code -ne 0 ] && { st=FAIL; fail=1; }
  echo "      -> $st (exit $code, $((SECONDS-start))s)"
  printf '%s %s exit=%s\n' "$id" "$st" "$code" >> "$LOG/SUMMARY.txt"
  return $code
}

command -v cargo >/dev/null || { echo "cargo not found; install via https://rustup.rs"; exit 10; }
{ echo "date: $(date -Is)"; rustc --version; cargo --version; uname -a; } > "$LOG/00_environment.log"
cat "$LOG/00_environment.log"

if command -v python3 >/dev/null; then
  packs=(Dictionaries/Languages/en-US.acpack Dictionaries/Languages/hi-Latn.acpack)
  declare -A before; for p in "${packs[@]}"; do before[$p]=$(sha256sum "$p" | cut -d' ' -f1); done
  step dictpack_rebuild python3 scripts/build_dictpacks.py
  same=1
  for p in "${packs[@]}"; do
    a=$(sha256sum "$p" | cut -d' ' -f1)
    [ "$a" = "${before[$p]}" ] || same=0
    echo "$p identical=$([ "$a" = "${before[$p]}" ] && echo true || echo false)" >> "$LOG/01_dictpack_rebuild.log"
  done
  if [ $same -eq 1 ]; then echo "01b_dictpack_identical PASS" >> "$LOG/SUMMARY.txt"; else echo "01b_dictpack_identical FAIL" >> "$LOG/SUMMARY.txt"; fail=1; fi
fi

step fmt_check cargo fmt --all -- --check
if step cargo_check cargo check --workspace --all-targets; then
  step cargo_test cargo test --workspace --no-fail-fast
  # Full-strength dictionary gate (all 82k+ valid words, accuracy samples): needs an optimised build.
  step pack_gate_release cargo test -p ac-dictpack --test shipped_packs --release
  [ "${1:-}" = "--skip-clippy" ] || step cargo_clippy cargo clippy --workspace --all-targets -- -D warnings
else
  echo "cargo check failed: skipping test/clippy (cannot run until it compiles)."
fi

echo "================ SUMMARY ================"; cat "$LOG/SUMMARY.txt"
echo "Logs: $LOG"
exit $fail
