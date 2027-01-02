#!/bin/sh
# Installs the git hook (safe to run again): pre-push = the secret scan T11.
# .git/hooks/ is not under version control → run this again in a new clone or on a new machine.
# T11 (2026-10-25): scans ① the history and ② untracked files; one hit or more stops the push (exit 1). Prints counts, never the values.
# Limits: `git push --no-verify` goes around it; ② does not see what .gitignore covers.
# 12-09: no hit when a letter or digit stands before sk- (12 false alarms from words like risk-across-…).
set -e
root="$(git rev-parse --show-toplevel)"
hook="$(git rev-parse --git-path hooks)/pre-push"      # in a worktree .git is a file

cat > "$hook" <<'HOOK_EOF'
#!/bin/sh
# T11 (2026-10-25) — push gate: secret scans ① and ②. One hit or more stops the push.
#  ① commits not pushed yet ② untracked files — prints only how many, never the value.
# Limit: `git push --no-verify` goes around it.
#       This file is local to each clone (.git/hooks/) — scripts/install_git_hooks.sh writes it anew.
PAT='(^|[^A-Za-z0-9])sk-[A-Za-z0-9_-]{20,}|ghp_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|AKIA[0-9A-Z]{16}|xox[baprs]-[A-Za-z0-9-]{10,}|AIza[0-9A-Za-z_-]{35}|[0-9]{8,10}:[A-Za-z0-9_-]{30,}|BEGIN [A-Z ]*PRIVATE KEY|discord(app)?\.com/api/webhooks/[0-9]{5,}|aws_secret_access_key[^A-Za-z0-9]{0,3}[A-Za-z0-9/+=]{40}'
# Takes out exactly the published example values of the test data before counting — the token of Telegram's bot documentation and a made-up Slack value (user approval 12-21). The patterns stay as they are.
ALLOW='AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsawz|xoxb-1111-2222-abcdEFGH'
# Something that cannot be read is no "0 hits": the push stops (2027-01-02: a commit git could not read went through as clean).
stop() { echo "BLOCK(T11): $1 — push stopped, nothing was proven." >&2; exit 1; }
t=$(mktemp -d) || stop "no temporary folder"
trap 'rm -rf "$t"' EXIT
hits() { sed -E "s/$ALLOW//g" "$1" > "$t/clean" || return 2; grep -cEia "$PAT" "$t/clean"; [ $? -le 1 ]; }      # grep: 1 = no hit, 2 = could not look
bad=0
while read -r _lref _lsha _rref _rsha || [ -n "$_lsha" ]; do
  case "$_lsha" in 0000000000000000000000000000000000000000|"") continue;; esac
  git log -p "$_lsha" --not --remotes=origin > "$t/log" || stop "the commits could not be read"
  n=$(hits "$t/log") || stop "the commits could not be searched"
  bad=$((bad + n))
done
# ② untracked — files over 2 MiB are not scanned (large output would hold up the push), but their number is shown as a warning.
git -c core.quotePath=false ls-files -o --exclude-standard > "$t/new" || stop "the untracked files could not be listed"
big=0; : > "$t/all"
while IFS= read -r f; do
  case "$f" in \"*) stop "an untracked file with an odd name was not scanned: $f";; esac
  [ -f "$f" ] || continue      # a link to a folder, or gone since: nothing to read
  size=$(wc -c < "$f") || stop "$f could not be read"
  if [ "$size" -gt 2097152 ]; then big=$((big + 1)); else cat "$f" >> "$t/all" || stop "$f could not be read"; echo >> "$t/all"; fi
done < "$t/new"
n=$(hits "$t/all") || stop "the untracked files could not be searched"
bad=$((bad + n))
[ "$big" -eq 0 ] || echo "T11 warning: ${big} untracked files over 2 MiB were not scanned — check them by hand." >&2
if [ "$bad" -ne 0 ]; then
  echo "BLOCK(T11): secret-pattern hits=$bad — push stopped. The values are not printed." >&2
  exit 1
fi
exit 0
HOOK_EOF

chmod +x "$hook"
echo "✅ pre-push installed: $hook  (T11 scan gate)"
echo "   sha256: $(shasum -a 256 "$hook" | awk '{print $1}')"
