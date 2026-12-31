# Design principles — invariants, what we aim for, what we avoid

> Read this before changing anything. Structure: `docs/ARCHITECTURE.md` · How to change things: `docs/DEVELOPMENT.md`.
> Every principle lists **why** and **what enforces it**. A principle with no enforcement gets broken sooner or later — when you add a principle, add its enforcement too.

## 1. Invariants

| Rule | Why | Enforced by |
|---|---|---|
| **Paper trading only.** Real orders, going live and changing sizes are decided by a person | Only money that can be lost, only what has been verified | No real-exchange order path exists in the code · `rust/at-engines/tests/house_rules.rs` |
| **Leverage 1.** One exception: the short leg of a hedge strategy (two markets, more than one leg), up to 2 | Closes the road that ends in forced liquidation | `rust/at-runtime/src/perp.rs` · `house_rules.rs` |
| **Verified strategies are not re-tuned.** Decisions (signals, exit conditions, sizing formulas) stay as they are | Overfitting: tuned numbers do not hold in the future | Trade-by-trade settlement diff (`at-ops gate`) · `tests/golden/` |
| **A new strategy goes to paper trading only when its verdict is "pass", and only after asking** | Verification is automatic, the decision is human | `at-lab judge` |
| **"It works" and "it is worthless" are said with numbers** | Words can be wrong without anyone noticing | Reports carry the last line of the verification output |

## 2. What we aim for

### 2.1 Backtest = live
A backtest of a live strategy runs with the same config, filters, gates, data sources and fill rules as live. A difference is a bug, and the backtest is changed to match live (changing live to match a backtest is a human decision).
- **How**: replay and live call the same `Engine` in the same order. Config → spec goes through the same function; the keys that differ are decided in one place, `Place` in `rust/at-engines/src/spec.rs`. Market data is the same store, cut to what was public at that time.
- **Enforced by**: the parity watch (`rust/at-jobs/src/parity.rs`) — every time a bar closes it compares the paper ledger with a replay of the same engine.
- A research variant that differs on purpose says so in its result: "differs from live: what".

### 2.2 Check the result of every call
1. **Return failures.** Do not log one line and carry on.
2. **Check answers that claim success.** HTTP 200 and exit code 0 are not evidence. At the point of receipt, look at: an error code in the body, emptiness, whether the whole requested range and count arrived, whether the values make sense.
3. **Look at the result again when done.** Re-read the output using the conditions its consumer requires.
4. **Say "unknown" when a value is unknown.** Never turn a failure into 0, an empty list or a stale value.
5. **Write tests that inject failure**: an error answer, a 200 with an empty body, a short answer, an odd value.
- **Enforced by**: `a_dropped_failure_says_why` in `house_rules.rs` — a line that drops a failure (`let _ =`, `.ok();`, `Err(_) =>`) must say why on that same line.
- **Cases**: minute bars fetched for a shorter range than needed and reported as "all fetched" · an exchange's 200 + empty list refusal read as "end of data".

### 2.3 Never run silently differently
Wrong config, broken data and unknown syntax stop the work and say where.
- Every config key is read by the code, so a misspelt key cannot silently become a default — `every_setting_is_read_by_the_code` in `house_rules.rs`.
- Unknown YAML syntax and duplicate keys are errors with a line number — `rust/at-runtime/src/yaml.rs`.
- Replay checks for broken data before it starts. Replay keeps using the last value when a series ends, so without this check a fake price produces profit and loss — `rust/at-engines/src/inputs.rs`.
- Config keys that have not been mapped are rejected, not skipped — `rust/at-engines/src/spec.rs`.

### 2.4 Strategies only decide
- No symbol names in strategy code. Symbols, reference symbols and exclusion lists live only in `config.yaml`.
- Strategy files never place orders or write the ledger directly. Orders go through `Ctx::send` and nothing else.
- Shared entry, exit, settlement and guard code lives in the engine floor (`at-runtime`). It is not split into small modules — one place to fix.
- **Enforced by**: `no_symbol_in_strategy_code` and `strategies_never_write_the_ledger` in `house_rules.rs`.

### 2.5 One door
If two paths do the same job, only one of them gets fixed.
- Outbound requests: one door, `rust/at-data/src/door.rs`. Three incidents came from guarding the retry interval separately on each path.
- Storage: one gate, `rust/at-data/src/gate.rs`. Orders: `rust/at-runtime/src/orders.rs`. Ledger writes: one thread.
- Web routes: one table per group (`ROUTES`); every request: one guard (`rust/at-web/src/guard.rs`).

### 2.6 A bug starts with a failing test
1. Write a failing test → 2. fix → 3. break the code on purpose to see that the test really bites (`at-ops mutate`, lists in `tests/mutations/`).
- Fixing a problem leaves at least one thing that prevents it from coming back: a guard, a test or a record.
- **Unit tests prove mechanism only.** Profitability is claimed only from backtests and forward tests.
- A reproduction test from a reviewer counts as a defect only if it fails on the code before the fix.

### 2.7 One at a time, in order
Heavy work (tests, builds, settlement, deploys) runs one at a time through `at-ops lock`. A deploy avoids bar closes and backs up the ledger first (`at-ops release`). A procedure that repeats becomes one command — the second time a throwaway script is used, it moves into `at-ops`.

### 2.8 Research is written down before it is looked at
- Pass criteria, sample and number of looks are written **before seeing results** (pre-registration, `docs/*-prereg.md`).
- Costs (fees, slippage, funding) are included, future data is not used, delisted symbols are included.
- Rejections are kept. Check the record before proposing the same idea again.
- Expectations are quoted from the worst exchange.

## 3. What we avoid

| Do not | Why | Instead |
|---|---|---|
| Turn a failure into 0, an empty list or a stale value | Screens and calculations trust a wrong value | Return an error and show "unknown" |
| Cover failures with `let _ =`, `.ok()`, an empty `catch`, `\|\| true` | The failure disappears | Return it, or say why on that line if it really can be ignored |
| Symbol names or ledger access in strategy code | Strategy, symbols and execution get tangled | Config and `Ctx` |
| Re-tune the parameters of a verified strategy | Overfitting | Do not touch without forward validation |
| Backtest-only shortcuts (fill at the same bar's close, no delay, no costs) | Profit that vanishes live | The same fill rules as live |
| New external crates, indicator libraries, forks | You inherit someone else's bugs and upgrades | Write it in-house (four external crate families today) |
| A second path that does the same job | Only one side gets fixed | One door (2.5) |
| Split shared code into small modules | The places to fix scatter | Keep it in the engine floor |
| Leave unused code around | Readers think it is alive | Delete it (history is in git) |
| Write performance numbers in documents | Wrong the next day | Read them from the screens and the settlement. One exception: `docs/EXAMPLES.md`, the dated output of the three samples and the command that prints it |
| Peek at research data early, or change rules on interim results | The verdict is contaminated | Once, as pre-registered |
| Get around a blocking guard by another route | The guard loses its meaning | Fix the cause or ask a person |
| Wait by polling | Costs without progress | Leave it to notifications and background jobs, do other work |

## 4. What a person decides

Real orders · going live · amounts and weights · raising leverage · adding a new strategy · anything that leaves the machine (push, publish, send) · irreversible deletion. An approval covers that one action only.
Restarting, deploying, bug-fixing and verifying the paper system do not need to be asked.

## 5. When principles collide

1. Safety (section 1) > correctness (2.1–2.3) > simplicity (2.4–2.5) > speed.
2. If live and backtest differ, live is the reference.
3. If a document and the code differ, the code is the reference and the document gets fixed.
4. A decision that has been made is not reopened. Only a new fact that would change it justifies coming back with options.

## 6. Known limits

In code, a `shortcut:` comment states what the limit is and when to upgrade.
