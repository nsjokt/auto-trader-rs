#!/bin/bash
# Rust tests that run without the market data (data/snapshots). Called from rust/. Before a push, once in a fresh clone (skill deploy-verify).
set -eo pipefail
bad=0
for c in at-*/; do
  c=${c%/}; pick=(--lib --bins)
  for f in "$c"/tests/*.rs; do
    [ -e "$f" ] || continue
    if grep -qE 'data/snapshots|equals?_golden\(' "$f" && ! grep -q '^//! Runs in CI too' "$f"; then echo "left out $f"; else pick+=(--test "$(basename "$f" .rs)"); fi
  done
  [ -e "$c/src/lib.rs" ] || pick=("${pick[@]/--lib}")
  cargo test --release --locked --no-fail-fast -p "$c" ${pick[@]} || bad=1
done
exit $bad
