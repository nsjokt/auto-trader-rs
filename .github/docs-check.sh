#!/bin/bash
# Document check — called from the repository root. ① every design and plan document is in the index docs/README.md ② the paths and pictures the main documents name exist.
# Last line = the verdict. Why: a design that is not in the index is as good as none, and a document that points to a missing file sends the reader to the wrong place.
set -uo pipefail
export LC_ALL=C
bad=0; n=0
[ -s docs/README.md ] || { echo "verdict: fail — no docs/README.md"; exit 1; }
while IFS= read -r f; do
  r=${f#docs/}; b=$(basename "$r")
  case "$r" in memory_archive_*) continue;; esac
  case "$r" in superpowers/*) ;; *) echo "$b" | grep -qE 'design|plan|architecture|RUNBOOK' || continue;; esac
  n=$((n+1))
  grep -qF "(${r})" docs/README.md || { echo "not in the index: docs/$r"; bad=$((bad+1)); }
done < <(find docs -name '*.md' -type f | sort)
min=20; [ -d rust/at-engines/src/private ] || min=-1      # the public copy (no private part) carries only the main documents, checked below
[ "$n" -gt "$min" ] || { echo "found only $n design and plan documents — the check does not find what it should look at"; bad=$((bad+1)); }
p=0
for d in README.md docs/README.md docs/ARCHITECTURE.md docs/PRINCIPLES.md docs/DEVELOPMENT.md; do
  [ -s "$d" ] || { echo "missing: $d"; bad=$((bad+1)); continue; }
  base=$(dirname "$d")
  while IFS= read -r x; do      # `path` — only with a slash and an extension
    case "$x" in data/*|results/*|reports/*|logs/*|rust/target/*|*'<'*|*'*'*|*…*|*NNN*|*YYYY*) continue;; esac
    p=$((p+1))
    [ -e "$x" ] || [ -e "rust/$x" ] || [ -e "$base/$x" ] || { echo "$d: no such path \`$x\`"; bad=$((bad+1)); }
  done < <(grep -oE '`[A-Za-z0-9_.][A-Za-z0-9_./-]*/[A-Za-z0-9_./-]*\.(md|rs|ts|tsx|yaml|yml|sh|json|toml|svg)`' "$d" | tr -d '`' | sort -u)
  while IFS= read -r x; do      # ](link) — outside addresses are left out
    case "$x" in http*|'#'*) continue;; esac
    p=$((p+1))
    [ -e "$base/$x" ] || { echo "$d: no such link ($x)"; bad=$((bad+1)); }
  done < <(grep -oE '\]\([^)]+\)' "$d" | sed -E 's/^\]\(//; s/\)$//' | sort -u)
done
[ "$p" -gt 50 ] || { echo "found only $p paths — the check does not find what it should look at"; bad=$((bad+1)); }
if [ "$bad" -eq 0 ]; then echo "verdict: pass — all $n designs and plans are in the index, all $p paths exist"; else echo "verdict: fail $bad"; exit 1; fi
