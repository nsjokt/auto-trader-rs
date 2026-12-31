# auto_trader — automated trading for any market, on paper

One program meant for every market: crypto and stocks, Korea, the US and other countries. Every market plugs in the same way, as one file that answers the same questions (trading calendar, currency, time zone, price source). Everything is written in Rust (the web UI is TypeScript) and runs in Docker. Built by one individual for personal use.

> **Trading with real money has not been tested yet.** Everything so far is paper trading: real prices, simulated orders. The program cannot send an order to a real exchange.

Where it stands today:

| Market | Prices and charts | Testing a strategy | Paper trading |
|---|---|---|---|
| Crypto (Binance, OKX, Upbit) | yes | yes | yes — what is published here trades on Binance |
| US stocks | daily bars | not yet | yes, but its strategies are not published |
| Korean stocks (KOSPI) | daily bars | not yet | not yet |
| Another country or exchange | [one file to add](docs/DEVELOPMENT.md) | — | — |

![Home — is everything OK, how much was made, what it is doing now](docs/img/home.png)

![Chart of the example strategy](docs/img/chart.png)

Both pictures are the demo below, a minute after its first start: nothing bought, because the price is under its average.

- **One example strategy.** This repository carries the frame and one basic strategy — the trend satellite (`directional`: hold spot while the close is above a moving average) — plus manual paper orders from the screen.
- **The other strategies are not published.** The operating copy adds them through the same registration table (`rust/at-engines/src/registry.rs`); their code, config, documents and results stay private.

> Backtest and paper-trading results do not guarantee future returns. No performance numbers are written here — read the current values from the screens and from the settlement (`at-ops settle`).

![System — nine services and where data flows](docs/img/system.svg)

## What always holds
- Leverage 1, enforced in code. One exception: the short leg of a hedge strategy (none is published here), up to 2.
- The trading binary accepts no mode other than `paper`. There is no code path that sends an order to a real exchange.
- A strategy that uses a stop-loss key (`sl_pct`) does not start without it, and new entries are blocked when the account draws down hard.

## Layout
| Path | What |
|---|---|
| `config.yaml` | Which strategies run, with how much |
| `rust/at-engines` · `at-core` · `at-runtime` · `at-bot` | Strategies and their registration table · math · orders and ledger · the trading binary |
| `rust/at-data` | Fetching and storing market data |
| `rust/at-web` · `webapp` | Web server · web UI |
| `rust/at-jobs` | Scheduled jobs · messenger · LLM judgement ledgers |
| `rust/at-lab` · `at-pine` | Strategy-candidate testing · Pine-to-Rust conversion |
| `strategies/` | Strategies as files, one Pine file each |
| `rust/at-ops` | Tests · settlement · deploy · checks |

## Try it
Needed: Docker. No keys, no account.
```bash
docker compose -f compose.demo.yml up --build
```
Then open `http://127.0.0.1:8000/app/`. The first build takes a few minutes. It fetches the daily bars of BTC and ETH from Binance's public addresses (they do not answer from every country), judges them with the example strategy at once and at every daily close (00:00 UTC), and trades on paper only. An empty list of holdings means the price is below its average. Other port: `DASH_PORT=8017` in front. Remove everything it stored: `docker compose -f compose.demo.yml down -v`.

## Working on it
Needed: Docker, Rust (rustup), Node 22.
```bash
cp .env.example .env                                   # fill in values; never commit it
(cd rust && cargo build --release --locked -p at-ops)
(cd webapp && npm ci)
(cd rust && cargo test --release --locked)             # every test (the replay goldens need market snapshots in data/snapshots)
rust/target/release/at-ops status                      # the last line is the verdict
```
The stack file of the operating copy (nine services) is not published; `compose.demo.yml` runs the five that trading and the screens need. Run a tool with no arguments to see its usage (`at-ops`, `at-lab`).

## Adding a strategy
**As a file, to test an idea:** put one Pine file in `strategies/` (sample: `strategies/sma_trend.pine`), build, and `at-lab plugins` lists it; `at-lab <name>` measures it and `at-lab judge <name>` gives a verdict. Header and commands: `docs/DEVELOPMENT.md` section 3. A general engine can then trade it on paper: switched on in the config, never by itself.

**As an engine that trades on paper:** write its engine file next to `rust/at-engines/src/directional.rs`, add one record to the table in `rust/at-engines/src/registry.rs` (id, label, legs, config translation, live and replay builders, data feed, judgement rule, chart plan), and give it a section in `config.yaml`. Nothing else names a strategy — `rust/at-engines/tests/house_rules.rs` checks that strategy files hold no symbol names and never write the ledger.

## Documentation
| Document | Read it for |
|---|---|
| `docs/ARCHITECTURE.md` | Structure: services, crates, the path of one bar, order states |
| `docs/PRINCIPLES.md` | Invariants, what we aim for, what we avoid |
| `docs/DEVELOPMENT.md` | Commands, where to change what, the change procedure |
| `docs/README.md` | Documentation index |

Design documents from before 2026-12-28 are in Korean. Everything else is in English; the screens can be switched to Korean.

## Notices
- Built by one person for their own use. Running a crypto trading bot with other people's money may fall under Virtual Asset Service Provider (VASP) regulation in South Korea. Past performance does not guarantee future results, and paper results do not show how real orders would fill.
- This is not investment advice. Users are responsible for their own losses (`LICENSE` = MIT, no warranty).
- Market data and the ledger (most of `data/`) are not in the repository. Tests that need data do not run without it (`.github/ci-rust.sh` filters them out).
- Report security problems through GitHub's private vulnerability reporting, not a public issue.
- Third-party code: charts use TradingView lightweight-charts (Apache-2.0).
