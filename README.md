# auto_trader

An automated trading program for crypto and US stocks, built by one individual in Korea for personal use. Everything is written in Rust (the web UI is TypeScript) and runs in Docker.

- **Paper trading only.** There is no code path that sends an order to a real exchange.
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
| `rust/at-ops` | Tests · settlement · deploy · checks |

## Running it
Needed: Docker, Rust (rustup), Node 22.
```bash
cp .env.example .env                                   # fill in values; never commit it
(cd rust && cargo build --release --locked -p at-ops)
(cd webapp && npm ci)
(cd rust && cargo test --release --locked)             # every test (the replay goldens need market snapshots in data/snapshots)
rust/target/release/at-ops status                      # the last line is the verdict
```
The UI is at `http://127.0.0.1:8000/app/` once the services run (`Dockerfile` builds every image; the stack file of the operating copy is not published). Run a tool with no arguments to see its usage (`at-ops`, `at-lab`).

## Adding a strategy
Write its engine file next to `rust/at-engines/src/directional.rs`, add one record to the table in `rust/at-engines/src/registry.rs` (id, label, legs, config translation, live and replay builders, data feed, judgement rule, chart plan), and give it a section in `config.yaml`. Nothing else names a strategy — `rust/at-engines/tests/house_rules.rs` checks that strategy files hold no symbol names and never write the ledger.

## Documentation
| Document | Read it for |
|---|---|
| `docs/ARCHITECTURE.md` | Structure: services, crates, the path of one bar, order states |
| `docs/PRINCIPLES.md` | Invariants, what we aim for, what we avoid |
| `docs/DEVELOPMENT.md` | Commands, where to change what, the change procedure |
| `docs/README.md` | Documentation index |

Many code comments are still in Korean; the move to English is in progress.

## Notices
- Built by one person for their own use. Running a crypto trading bot with other people's money may fall under Virtual Asset Service Provider (VASP) regulation in South Korea. Past performance does not guarantee future results.
- This is not investment advice. Users are responsible for their own losses (`LICENSE` = MIT, no warranty).
- Market data and the ledger (most of `data/`) are not in the repository. Tests that need data do not run without it (`.github/ci-rust.sh` filters them out).
- Report security problems through GitHub's private vulnerability reporting, not a public issue.
- Third-party code: charts use TradingView lightweight-charts (Apache-2.0).
