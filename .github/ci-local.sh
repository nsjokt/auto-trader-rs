#!/bin/bash
# Before a push: the GitHub tests (ci.yml) in this Mac's docker, under the same conditions — a fresh clone of what is committed, Linux, Node 22, an ordinary user, a machine just switched on. Last line = the verdict.
# Why: three things in one day (12-28) passed on the Mac and broke only on GitHub — a calculation that comes out differently in another Node version, a command that stops the tests, the uptime of the machine.
set -eo pipefail
root=$(git rev-parse --show-toplevel)
d=$(mktemp -d /private/tmp/at_ci.XXXXXX)
trap 'rm -rf "$d"' EXIT
git clone -q --no-local "$root" "$d/src"
echo "300.00 900.00" > "$d/uptime"
echo "commit $(git -C "$d/src" log --oneline -1)"
bad=0
run() { docker run --rm --cpus 5 --memory 6g -v "$d/src:/src:ro" "$@"; }
run node:22-bookworm-slim sh -ec 'cp -r /src /w; cd /w/webapp; npm ci --no-audit --no-fund; npx tsc --noEmit; npx vitest run --no-file-parallelism; npm run build' > "$d/web.out" 2>&1 || { bad=1; grep -aE 'FAIL|Error' "$d/web.out" | head -20 || tail -20 "$d/web.out"; }
grep -aE 'Tests ' "$d/web.out" || true      # if missing it was already counted as a failure above
# docker no longer mounts anything into /proc (OrbStack 2.3, 2027-01-01), so the uptime is laid over from inside; the tests run without that right
run --cap-add SYS_ADMIN -v "$d/uptime:/uptime:ro" rust:1-bookworm bash -ec 'mount --bind /uptime /proc/uptime; apt-get -qq update; apt-get -qq install -y sqlite3 lsof nodejs; useradd -m runner; cp -r /src /w; chown -R runner /w
  su runner -c "export PATH=/usr/local/cargo/bin:\$PATH RUSTUP_HOME=/usr/local/rustup CARGO_HOME=/home/runner/.cargo; cd /w/rust; timeout 5400 bash ../.github/ci-rust.sh"' > "$d/rust.out" 2>&1 || { bad=1; grep -aE 'FAILED|panicked|^error' "$d/rust.out" | head -20 || tail -20 "$d/rust.out"; }
run node:22-bookworm-slim bash -ec 'cd /src && bash .github/docs-check.sh' > "$d/docs.out" 2>&1 || { bad=1; tail -20 "$d/docs.out"; }
grep -aE '^verdict' "$d/docs.out" | sed 's/^verdict/documents/' || true      # if missing it was already counted as a failure above
# The public copy (M107.3): unpacks only what is exported, looks for private names, then builds and tests it on its own — so that it does not rot
if [ -e "$root/.github/public-check.sh" ]; then      # not in the public copy itself
bash "$root/.github/public-check.sh" "$d/public" > "$d/public.out" 2>&1 || { bad=1; tail -20 "$d/public.out"; }
grep -aE '^verdict' "$d/public.out" | sed 's/^verdict/public copy/' || bad=1      # no verdict line = a failure
fi
n=$(grep -aoE 'ok\. [0-9]+ passed' "$d/rust.out" | awk '{s+=$2} END{print s+0}') || true      # nothing found = 0, a failure two lines below
echo "Rust passed $n"
[ "$n" -gt 0 ] || bad=1
[ $bad = 0 ] && echo "verdict: pass" || { echo "verdict: fail"; exit 1; }
