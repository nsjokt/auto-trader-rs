#!/bin/bash
# 푸시 전에 GitHub 자동 시험(ci.yml)을 이 맥의 도커에서 똑같이: 커밋된 것만 새로 받은 사본 · 리눅스 · Node 22 · 일반 계정 · 방금 켜진 기계. 마지막 줄 = 판정.
# 맥에서 다 통과해도 GitHub 에서만 깨지던 것(12-28 하루에 셋): Node 판의 계산 차이 · 시험을 끄는 명령 · 기계가 켜진 시간.
set -eo pipefail
root=$(git rev-parse --show-toplevel)
d=$(mktemp -d /private/tmp/at_ci.XXXXXX)
trap 'rm -rf "$d"' EXIT
git clone -q --no-local "$root" "$d/src"
echo "300.00 900.00" > "$d/uptime"
echo "commit $(git -C "$d/src" log --oneline -1)"
bad=0
run() { docker run --rm --cpus 5 --memory 6g -v "$d/src:/src:ro" -v "$d/uptime:/proc/uptime:ro" "$@"; }
run node:22-bookworm-slim sh -ec 'cp -r /src /w; cd /w/webapp; npm ci --no-audit --no-fund; npx tsc --noEmit; npx vitest run --no-file-parallelism; npm run build' > "$d/web.out" 2>&1 || { bad=1; grep -aE 'FAIL|Error' "$d/web.out" | head -20 || tail -20 "$d/web.out"; }
grep -aE 'Tests ' "$d/web.out" || true      # if missing it was already counted as a failure above
run rust:1-bookworm bash -ec 'apt-get -qq update; apt-get -qq install -y sqlite3 lsof nodejs; useradd -m runner; cp -r /src /w; chown -R runner /w
  su runner -c "export PATH=/usr/local/cargo/bin:\$PATH RUSTUP_HOME=/usr/local/rustup CARGO_HOME=/home/runner/.cargo; cd /w/rust; timeout 5400 bash ../.github/ci-rust.sh"' > "$d/rust.out" 2>&1 || { bad=1; grep -aE 'FAILED|panicked|^error' "$d/rust.out" | head -20 || tail -20 "$d/rust.out"; }
run node:22-bookworm-slim bash -ec 'cd /src && bash .github/docs-check.sh' > "$d/docs.out" 2>&1 || { bad=1; tail -20 "$d/docs.out"; }
grep -aE '^verdict' "$d/docs.out" | sed 's/^verdict/documents/' || true      # if missing it was already counted as a failure above
# 공개본(M107.3): 내보낼 것만 풀어 비공개 이름 검사 + 그것만으로 빌드·시험 — 공개 모양이 썩지 않게
bash "$root/.github/public-check.sh" "$d/public" > "$d/public.out" 2>&1 || { bad=1; tail -20 "$d/public.out"; }
grep -aE '^verdict' "$d/public.out" | sed 's/^verdict/public copy/' || bad=1      # no verdict line = a failure
n=$(grep -aoE 'ok\. [0-9]+ passed' "$d/rust.out" | awk '{s+=$2} END{print s+0}')
echo "Rust passed $n"
[ "$n" -gt 0 ] || bad=1
[ $bad = 0 ] && echo "verdict: pass" || { echo "verdict: fail"; exit 1; }
