#!/bin/bash
# 문서 검사 — 저장소 루트에서 부른다. ① 설계·계획 문서는 모두 docs/README.md 색인에 있다 ② 주 문서가 적은 경로·그림은 실제로 있다.
# 마지막 줄 = 판정. 까닭: 색인에 없는 설계안은 없는 것과 같고, 없는 파일을 가리키는 문서는 읽는 사람을 틀린 곳으로 보낸다.
set -uo pipefail
export LC_ALL=C
bad=0; n=0
[ -s docs/README.md ] || { echo "verdict: fail — docs/README.md 없음"; exit 1; }
while IFS= read -r f; do
  r=${f#docs/}; b=$(basename "$r")
  case "$r" in memory_archive_*) continue;; esac
  case "$r" in superpowers/*) ;; *) echo "$b" | grep -qE 'design|plan|architecture|RUNBOOK' || continue;; esac
  n=$((n+1))
  grep -qF "(${r})" docs/README.md || { echo "색인에 없음: docs/$r"; bad=$((bad+1)); }
done < <(find docs -name '*.md' -type f | sort)
min=20; [ -d rust/at-engines/src/private ] || min=-1      # the public copy (no private part) carries only the main documents, checked below
[ "$n" -gt "$min" ] || { echo "설계·계획 문서를 $n 개만 찾음 — 검사가 대상을 못 찾고 있다"; bad=$((bad+1)); }
p=0
for d in README.md docs/README.md docs/ARCHITECTURE.md docs/PRINCIPLES.md docs/DEVELOPMENT.md; do
  [ -s "$d" ] || { echo "없음: $d"; bad=$((bad+1)); continue; }
  base=$(dirname "$d")
  while IFS= read -r x; do      # `경로` — 빗금과 확장자가 있는 것만
    case "$x" in data/*|results/*|reports/*|logs/*|rust/target/*|*'<'*|*'*'*|*…*|*NNN*|*YYYY*) continue;; esac
    p=$((p+1))
    [ -e "$x" ] || [ -e "rust/$x" ] || [ -e "$base/$x" ] || { echo "$d: 없는 경로 \`$x\`"; bad=$((bad+1)); }
  done < <(grep -oE '`[A-Za-z0-9_.][A-Za-z0-9_./-]*/[A-Za-z0-9_./-]*\.(md|rs|ts|tsx|yaml|yml|sh|json|toml|svg)`' "$d" | tr -d '`' | sort -u)
  while IFS= read -r x; do      # ](링크) — 바깥 주소는 뺀다
    case "$x" in http*|'#'*) continue;; esac
    p=$((p+1))
    [ -e "$base/$x" ] || { echo "$d: 없는 링크 ($x)"; bad=$((bad+1)); }
  done < <(grep -oE '\]\([^)]+\)' "$d" | sed -E 's/^\]\(//; s/\)$//' | sort -u)
done
[ "$p" -gt 50 ] || { echo "경로를 $p 개만 찾음 — 검사가 대상을 못 찾고 있다"; bad=$((bad+1)); }
if [ "$bad" -eq 0 ]; then echo "verdict: pass — 설계·계획 $n 개 모두 색인에 있음, 경로 $p 개 모두 있음"; else echo "verdict: fail $bad"; exit 1; fi
