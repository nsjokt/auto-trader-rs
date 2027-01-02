# Architecture

> The same in plain words: [`GUIDE.md`](GUIDE.md).
> Written from the code (2026-12-28). If this document and the code disagree, the code is right and this document gets fixed.
> Principles: `docs/PRINCIPLES.md` · How to change things: `docs/DEVELOPMENT.md` · Index of design documents: `docs/README.md`.

## 1. At a glance

auto_trader is built to trade any market on paper: crypto and stocks of any country, each market one file behind the same interface (`rust/at-data/src/venue.rs`). Today it trades crypto and US stocks. Everything is Rust; only the web UI is TypeScript (React). Nine Docker services run as one stack. Korean stocks are collected and shown on the chart; no engine trades them. There is no code path that sends an order to a real exchange.

This public copy carries the frame and one example strategy, the trend satellite (`directional`), plus the manual paper order. The operating repository adds more strategies the same way (section 5); they are not published.

![System — nine services and where data flows](img/system.svg)

The diagrams (`docs/img/*.svg`) are plain hand-written SVG in one style: the same grid, the same cards, blue for the order path and the shared stores, amber for standby and unknown. Edit the files directly. They carry no `width`/`height` attributes on purpose — GitHub's file view otherwise shrinks only the width and leaves blank bands above and below.

## 2. Crates (`rust/`)

| Crate | What it does | Internal deps |
|---|---|---|
| `at-core` | Pure math: paper-fill slippage (`fill.rs`), the shared guard verdict (`guard.rs`), performance metrics (`perf.rs`) | none |
| `at-pine` | Converter from Pine Script and Python to Rust and the runtime its output uses | none |
| `at-runtime` | The floor engines stand on: clock, replay driver, live loop, ledger, paper wallets (spot and perpetual), order states, risk limits, market-data reads, config reader | `at-core` |
| `at-engines` | Strategies (decisions) and assembly: the registration table (`registry.rs`), config into engine specs (`spec.rs`, `boot.rs`), an engine picked by the spec's `strategy` through the table. `plugins.rs` = the strategy files of `strategies/`, converted at build time; `plugin.rs` = the one engine that trades them on paper once switched on | `at-core` `at-pine` `at-runtime` |
| `at-bot` | The trading binary: `run` (live), `replay`, `spec` (build specs), `desk` (alerts and account watch) | `at-engines` `at-runtime` |
| `at-data` | Fetching, the storage gate, the store, prices, one interface per market (`venue.rs`: Binance, OKX, Upbit, US stocks, Korean KOSPI stocks) with its trading calendar, and the HTTP service that serves them | `at-core` `at-runtime` |
| `at-jobs` | The job scheduler and its jobs (reports, parity watch, backup, collection, LLM judgement ledgers) and the messenger | `at-data` `at-engines` `at-runtime` |
| `at-web` | Web server: route tables, guard, read routes, write routes, and the calculations the screens show | `at-core` `at-data` `at-jobs` `at-pine` `at-runtime` |
| `at-ops` | Host-side tool: tests, settlement, deploy, checks, mutation testing, bar-close emulator, watchdog | `at-jobs` `at-engines` `at-runtime` |
| `at-lab` | Strategy-candidate testing and LLM trading research. It only measures — it never changes trading, config or data | most of the above |

![Crate dependencies — they only point downward](img/crates.svg)

Dependencies only point downward (`at-core` → `at-runtime` → `at-engines` → binaries). There are four families of external crates: `serde_json`, `rusqlite`, `parquet`, `arrow-*`. HTTP is done by calling the system `curl` (no TLS crate is pulled in).

## 3. Services

| Service | Command | What it does |
|---|---|---|
| `marketdata` | `at-data serve` | Fetches bars, stores only those that pass the gate, serves prices, books and FX (port 8090, internal only) |
| `rustbot` | `at-bot run` | Runs every engine: bar-close decisions and the tick guard |
| `rustguard` | `at-bot run --owner rustguard` | Standby. If `rustbot` stops, it takes over the seat (lease) in the ledger and keeps watching stops and exits |
| `rustdesk` | `at-bot desk` | Work outside trading: alerts, account watch, interest and equity records, liveness line |
| `dashboard` | `at-web serve` | Web server (port 8000, host loopback only) |
| `scheduler` | `at-jobs run` | Spawns jobs as child processes on a timetable |
| `messenger` | `at-jobs discord` | Messenger commands and alerts |
| `liqcollector` | `at-jobs liq` | Collects liquidation data |
| `obcollector` | `at-jobs book` | Collects order book data |

All images are stages of one `Dockerfile`: UI build (`webapp`) → Rust build (`rust`) → runtime (`run`). Services that call an LLM use the `llm` stage, which adds the Claude CLI on top of `run`. `at-ops status` tells what is running now and which engines are up.

## 4. The path of one bar

![The path of one bar](img/bar.svg)

1. **Fetch** — `at-data` asks only for what is missing, 8 seconds after a bar closes (`collect.rs`). Every outbound request goes through one door (`door.rs`), and the retry interval is decided only there.
2. **Gate** — only bars that pass `gate.rs` are stored. Confirmed bars are never rewritten; values an exchange revises later are only logged.
3. **Store** — `<venue>/<market>/<symbol>/<bar>/day/<date>.parquet`; past months become one `month/<month>.parquet`. Only files listed in `manifest.json` are read (`store.rs`).
4. **Decide** — `at-runtime/src/live.rs` runs one engine: take the lease → restore from the ledger → bar-close decisions and the tick guard. Order: shutdown and lease > exit guard > bar decision.
5. **Order** — an engine orders only through `Ctx::send`. The order is recorded in the ledger as "sending" before it is sent; without evidence the result is "unknown"; unknown is resolved only by querying (`orders.rs`).
6. **Fill** — the paper wallet (`wallet.rs` spot, `perp.rs` perpetual) fills with the slippage model in `at-core`. Books come from the market data service, and directly from the exchange only when that service is down (`quotes.rs`, `direct.rs`).
7. **Record** — the ledger (SQLite) is written by one dedicated thread. A result is written with the wallet and the position in one transaction (`ledger.rs`).
8. **Show** — `at-web` reads the ledger and the store for the screens. The write routes only set switches and queue order requests; engines do the trading (`write.rs`).

### 4.1 States of one order

![States of one order](img/order.svg)

The states and the allowed moves are the `MOVES` table in `rust/at-runtime/src/orders.rs`. "sending" is written to the ledger before the order is sent (if the write fails, nothing is sent). No answer makes the order "unknown"; unknown is resolved only by querying and the order is never resent. If repeated queries stay unknown, new entries stop and an alert goes out. Late fills are still accepted after a cancel.

**Replay (backtest) takes the same path.** `at-runtime/src/replay.rs` calls the same `Engine` in the same order, and market data is the same store cut to "what was public at that time". Only the clock and the wallet location differ, and that difference is decided in one place: `Place` in `at-engines/src/spec.rs`.

## 5. Engines

An engine implements the `Engine` trait in `at-runtime/src/replay.rs`.

| Function | Meaning |
|---|---|
| `name` · `bar_seconds` | Name · bar length |
| `series` · `probe` | Market data it needs |
| `on_bar_close` | Bar-close decision (entries and exits) |
| `guard_targets` · `guard_close` | Stop and exit levels for the tick guard, and closing when one is hit |
| `on_tick` · `held` · `margin` · `continuous` | Tick decision · holdings · margin · whether the market is continuous (no calendar) |

### 5.1 How a strategy plugs in

A strategy is one record in the registration table, `rust/at-engines/src/registry.rs` (`Strategy`): its id, label and legs, a one-line and a longer description per screen language, how its config section becomes engine plans and a plan becomes a spec, its live and replay builders, the market data its replay reads (`Feed`), its forward judgement rule (`Judge`), and its chart plan. Every other place — spec building, boot, the data jobs, the parity watch, the settlement, the screens, the messenger's help — asks the table and never matches on a strategy name. The engine order is the order number given with each registration.

Private strategies sit under folders named `private/` (`rust/at-engines/src/private/` with their own registrations, and their config sections in a private.yaml under `config/` that is laid over `config.yaml`). Each crate with a private part has a `build.rs` that sets `cfg(private)` when the folder is there (and `AT_NO_PRIVATE` is not set), so the same sources build with or without them. The public copy leaves every `private/` folder out.

| File | Strategy |
|---|---|
| `directional.rs` | Trend satellite: hold spot while the close is above a moving average, with an emergency stop |
| `manual.rs` | Manual paper orders entered on the screen |

Symbols, timeframes, weights and constants are not in strategy code; they are in `config.yaml`. `at-bot spec` turns config into engine specs (json), and live and replay go through the same function. Config keys that have not been mapped are rejected, not silently skipped.

## 6. Where data lives

| What | Where | Who writes it |
|---|---|---|
| Config | `config.yaml`, `config/` | People |
| Engine specs | `rust/*.spec.json` on the data volume | `at-bot spec` |
| Market data | `market/` on the data volume (parquet) | `marketdata` only |
| Off-volume copy | `data/market_snapshot/` | `marketdata` (locked files only). Read by replay on the host |
| Ledger | SQLite on the data volume | Engines (one dedicated thread) |
| Equity and manual wallets | One json file per engine | That engine |
| Settlement and test results | `results/`, `reports/` | `at-ops` |

Market data and the ledger are not in the repository. Tests that need data do not run without it (`.github/ci-rust.sh` filters them out).

## 7. Scheduled jobs (`JOBS` in `rust/at-jobs/src/sched.rs`)

Times are Korea time. Each job runs as a child process, so one job dying does not take the scheduler down.

| Group | Jobs |
|---|---|
| Reports | `report_daily` · `evaluation_weekly` · `evaluation_monthly` · `morningbrief` |
| Watches | `paritywatch` (compares the paper ledger with a replay of the same engine) · `judgewatch` · `pricealert` · `basiswatch` · `bithumbcaution` |
| Data | `collect_top_n` · `appranks` · `maint_tiers` |
| Housekeeping | `alertflush` · `dbbackup` · `cleanup_events` |
| LLM judgement ledgers | `livejudge` · `livejudgepos` · `livejudgesns` · `livejudgeus` |

## 8. Web UI

- Server `at-web`: each group keeps its routes in its own `ROUTES` table and `route.rs` collects them (`stat`, `read_ledger`, `read_ops`, `read_chart`, `read_bars`, `read_board`, `write`). Every request passes the guard (`guard.rs`) before its handler.
- UI `webapp/src/pages`: board (`BoardPage`), engine (`EnginePage`), chart (`ChartPage`), ops (`OpsPage`), Pine (`PinePage`), assist (`AssistPage`). Charts use TradingView lightweight-charts.

## 9. Tools

| Tool | Use |
|---|---|
| `at-ops` | `gate` (all tests → settlement → trade-by-trade diff against the previous settlement) · `tests` · `settle` · `release` · `status` · `logs` · `screen` · `mutate` · `clock` · `drill` · `lock` · `tree` · `trades` · `watchdog` |
| `at-lab` | Measures strategy candidates with costs and gives a verdict (`judge`). Pine import. LLM indicator registration check (`llm check`) |
| `at-pine` | `convert` = Pine or Python source → Rust |

Run a tool with no arguments to see its usage.

## 10. Tests

| Where | What |
|---|---|
| `rust/*/tests/` | Tests per crate |
| `rust/at-engines/tests/house_rules.rs` | House rules: no symbol names in strategies · strategies never write the ledger · paper only and leverage 1 · a dropped failure says why · every config key is read by the code |
| `tests/golden/` | Reference values proving function-level and trade-level equality with the implementation the code was ported from (the published strategy's and the shared functions') |
| Mutation lists | Break the code in one place at a time and see whether a test catches it (`at-ops mutate`); the lists live with the operating repository |
| `webapp/src/**/*.test.tsx` | UI tests (vitest) |
| `.github/workflows/ci.yml` | On every push: UI type check, tests and build → Rust tests → documentation check → `.env` check |

## 11. Where the safety mechanisms are

| Mechanism | Where |
|---|---|
| Leverage 1 (only the hedge's short leg may go to 2) | `rust/at-runtime/src/perp.rs` |
| No mode other than paper | `rust/at-bot/src/main.rs`, `house_rules.rs` |
| Shared account limits and account halt | `rust/at-runtime/src/limits.rs`, `risk.rs` |
| An order is sent only after it is recorded | `rust/at-runtime/src/orders.rs` |
| Replay checks for broken input data first | `rust/at-engines/src/inputs.rs` |
| Unknown config syntax is an error with a line number | `rust/at-runtime/src/yaml.rs` |
| Holdings stay guarded when the market data service is down | `rust/at-runtime/src/direct.rs`, `rustguard` |

## 12. Good to know

- Headers that say "same as Python `…py`" record where the code was ported from. Python was deleted on 2026-12-26; today the reference is `tests/golden/` and the trade-by-trade settlement diff.

- Documents dated before 2026-12-28 are in Korean and are kept as a record.
