#!/bin/bash
# 시세 자료(data/snapshots) 없이 도는 Rust 시험. rust/ 에서 부른다. 푸시 전에는 새로 받은 사본에서 한 번(스킬 deploy-verify).
set -eo pipefail
bad=0
for c in at-*/; do
  c=${c%/}; pick=(--lib --bins)
  for f in "$c"/tests/*.rs; do
    [ -e "$f" ] || continue
    if grep -qE 'data/snapshots|equals?_golden\(' "$f" && ! grep -q '^//! CI 에서도 돈다' "$f"; then echo "left out $f"; else pick+=(--test "$(basename "$f" .rs)"); fi
  done
  [ -e "$c/src/lib.rs" ] || pick=("${pick[@]/--lib}")
  cargo test --release --locked --no-fail-fast -p "$c" ${pick[@]} || bad=1
done
exit $bad
