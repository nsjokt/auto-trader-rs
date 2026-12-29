# Development guide

> Structure: `docs/ARCHITECTURE.md` · Principles: `docs/PRINCIPLES.md` · Index of design documents: `docs/README.md`.

## 1. Setup

Needed: Docker, Rust (rustup), Node 22.

```bash
cp .env.example .env                                   # fill in values; never commit it
sh scripts/install_git_hooks.sh                        # secret scan before every push
(cd rust && cargo build --release --locked -p at-ops)
(cd webapp && npm ci)
```

Market data and the ledger are not in the repository. Without them the stack starts empty, and tests that need data are skipped (see `.github/ci-rust.sh`).

## 2. Commands

`at-ops` is `rust/target/release/at-ops`. The last line of every command is the verdict; the exit code is 0 or 1.

| Goal | Command |
|---|---|
| All Rust tests | `at-ops lock at-ops tests` |
| Before a deploy: tests → settlement → diff against the previous settlement | `at-ops lock --first at-ops gate` |
| UI checks | `cd webapp && npx tsc --noEmit && npx vitest run` |
| Same conditions as CI, before a push | `bash .github/ci-local.sh` |
| Does a test really bite? | `at-ops mutate tests/mutations/<list>.yaml --tests <names>` |
| Deploy and verify | `at-ops lock --first at-ops release all` → `at-ops status` → `at-ops screen` |
| What is running, what is wrong | `at-ops status` · `at-ops logs 15m` |
| Rehearse a bar close | `at-ops lock at-ops clock daily` |
| A separate working copy | `at-ops tree add <folder>` · remove with `at-ops tree rm <folder>` |

Heavy commands go through `at-ops lock` so only one runs at a time. `at-ops mutate` takes its own turns and is not wrapped in `lock`.

## 3. Where to change what

| Task | Where | Also required |
|---|---|---|
| Try a new strategy idea | A candidate file in `rust/at-lab/src/candidates/` (signals only) | Measure with costs via `at-lab`, verdict via `at-lab judge`. Write the pre-registration first |
| Import a Pine script | `at-pine convert`, `at-lab import` | Same verdict path as any candidate |
| Fix a bug in a live strategy | `rust/at-engines/src/<strategy>.rs` | Failing test first · settlement diff before and after · mutation check |
| Add a config key | `config.yaml` and its reader in `rust/at-engines/src/spec.rs` | `house_rules.rs` fails if the code does not read the key |
| Change shared entry, exit or guard behaviour | `rust/at-runtime/src/` | Trade-by-trade equality for every engine (`at-ops gate`) |
| Add a scheduled job | `JOBS` in `rust/at-jobs/src/sched.rs` | A timetable test; the job runs as a child process |
| Add a web route | The `ROUTES` table of the right file in `rust/at-web/src/` | Write routes only set switches or queue requests |
| Add a screen or widget | `webapp/src/` | A vitest test; `at-ops screen` after deploying |
| Register an indicator for LLM research | `config/llm_trials.yaml` | `at-lab llm check` |
| Add an outbound request | Through `rust/at-data/src/door.rs` | Tests for an error answer, an empty 200 and a short answer |

The strategy is separate from the symbol: symbols, reference symbols and exclusion lists are config, never code.

## 4. The change procedure

1. **Measure first.** Read the current state (git log, real files, real screens) before trusting a document.
2. **Write the failing test.** For a bug, the test must fail on the code before the fix.
3. **Make the smallest change that fully solves it.** Reuse what exists; add no option, wrapper or dependency nobody asked for.
4. **Verify.** `at-ops lock at-ops tests`; for anything that touches trading, `at-ops gate`. Read the verdict line — do not infer it.
5. **Prove the test bites.** Add the mutation to `tests/mutations/` and run `at-ops mutate`.
6. **Leave a recurrence guard.** A test, a guard or a record — at least one.
7. **Commit**, then deploy the paper system with `at-ops release` and confirm with `at-ops status`.

Changes that need a person first: real orders, going live, sizes and weights, leverage, adding a strategy to paper trading, pushing, publishing.

## 5. Tests

- Rust tests live in `rust/<crate>/tests/`. Tests that need market data mention `data/snapshots` and are skipped in CI.
- House rules (`rust/at-engines/tests/house_rules.rs`) read the source text. They fail when strategy code names a symbol, writes the ledger, drops a failure without saying why, or when a config key is not read.
- Golden files (`tests/golden/`) pin function-level and trade-level results. Do not regenerate them to make a test pass; a difference is the finding.
- Mutation lists (`tests/mutations/*.yaml`) hold one deliberate breakage per line. Every line must be caught.
- Unit tests prove mechanism. Profitability is shown only by backtest and forward results.

## 6. Reading a settlement difference

`at-ops gate` fails when the new settlement differs, trade by trade, from the previous one over the period the previous one covered. Before blaming the code, separate the two causes:

1. **Code** — build the trading binary from the commit before the change in a separate working copy and settle it on today's data: `at-ops settle --full --no-fetch --out <folder> --bot <old at-bot>`. If that equals today's settlement, the code did not cause the difference.
2. **Data** — list the input files that changed since the previous settlement. Sources revise history (adjusted equity prices move in the last digit; newly fetched minute bars replace an hourly approximation).

Compare two trade lists with `at-ops trades <before> <after>`.

What the comparison already forgives, so the gate does not fail on data alone (2026-12-29):

- **Last digits of stock trades** — the daily-bar source rewrites adjusted prices every morning. A stock trade row counts as the same when its text fields (date, ticker, side) are identical, its price differs by at most 2e-6 relative, and its money fields by at most one cent plus 1e-5 relative. Anything larger fails.
- **Unfilled transfer windows** — the settlement of a two-market (premium) engine fetches minute bars for transfer windows and replays until no window is empty, at most six rounds. If windows are still empty it says so and writes `unsettled: N` in the result; the next comparison then appends that reason to the difference line instead of leaving it unexplained.

## 7. Documentation rules

- **Language**: new documents are written in English. Documents dated before 2026-12-28 are in Korean and stay as a record. Code comments are in Korean.
- **Names**: `docs/YYYY-MM-DD-topic.md`. Suffixes carry meaning: `-design` (a design), `-plan` (steps), `-prereg` (criteria written before seeing results), `-result` / `-verdict` (what was measured and decided), `-review` (an independent review), `-audit`.
- **A design document** says: the problem, the decision, what was rejected and why, how it will be verified, what is left out. When the code lands, the document's first lines say so.
- **Register it**: every design and plan is listed in `docs/README.md`. CI fails if one is missing or if a path quoted in the main documents does not exist (`.github/docs-check.sh`).
- **Superseded documents** keep their file and get `[SUPERSEDED]` with a pointer in the title line.
- **No performance numbers** in documents that are meant to stay true. Numbers go into dated result documents.
- **Where things are**: current state and next task = `RESTART_PROTOCOL.md` · plan = `ROADMAP.md` · what was done = `HISTORY.md` · repeated procedures = `.claude/skills/`.

## 8. Commits and pushes

- One purpose per commit. The message says what changed and why.
- Before a push, run `bash .github/ci-local.sh`: it reproduces CI in Docker (fresh clone, Node 22, Debian, non-root user).
- Never commit `.env`, keys or tokens. The pre-push hook and CI both check.

## 9. Traps that have bitten

| Trap | What to do |
|---|---|
| A test passes on a Mac and fails on CI | CI is Linux, Node 22, a non-root user and a machine that just booted. Reproduce with `.github/ci-local.sh` |
| Two working copies sharing one cargo `target` | A stale binary from the other copy runs and passes. Give each copy its own target and look at the test count |
| A pipe hides a failing exit code | Use `set -o pipefail`, or read the verdict line |
| A local-time timestamp | Everything is UTC inside; only the timetable and displays are Korea time |
| Split-adjusted equity prices | The source returns adjusted values even when asked not to; restore raw prices with the split table |
| Replay with a series that ends early | Replay keeps the last value. `inputs.rs` must reject the gap first |
| The settlement differs after fetching data | See section 6 before touching code |
