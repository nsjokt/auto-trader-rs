# auto_trader — automated trading for any market, on paper

One program meant for every market: crypto and stocks, Korea, the US and other countries. Every market plugs in the same way, as one file that answers the same questions (trading calendar, currency, time zone, price source). Everything is written in Rust (the web UI is TypeScript) and runs in Docker. Built by one individual for personal use.

> **Trading with real money has not been tested yet.** Everything so far is paper trading: real prices, simulated orders. The program cannot send an order to a real exchange.

![The trades of a tested strategy on the chart: where it bought, where it sold, what each trade made, and the checks it failed](docs/img/trades.gif)

A sample strategy of this repository on the screen Tests: 56 trades since 2017, 12 of them won. It earned about as much as holding the coin and failed the checks, as most ideas do. You can run the same thing yourself: [docs/EXAMPLES.md](docs/EXAMPLES.md).

Where it stands today:

| Market | Prices and charts | Testing a strategy | Paper trading |
|---|---|---|---|
| Crypto (Binance, OKX, Upbit) | yes | yes | yes — what is published here trades on Binance |
| US stocks | daily bars | not yet | yes, but its strategies are not published |
| Korean stocks (KOSPI) | daily bars | not yet | not yet |
| Another country or exchange | [one file to add](docs/DEVELOPMENT.md) | — | — |

- **Basic strategies only.** This repository carries the frame, one strategy with an engine of its own (`directional`: hold spot while the close is above a moving average) and three samples, in Pine, Python and Rust, five more strategy files that trade about three times a day in the demo, plus manual paper orders from the screen. Ten more rules in Rust are there to be tested, not traded.
- **The other strategies are not published.** The operating copy adds them through the same registration table (`rust/at-engines/src/registry.rs`); their code, config, documents and results stay private.

> Backtest and paper-trading results do not guarantee future returns. The only performance numbers in this repository are the backtests of the three samples in [docs/EXAMPLES.md](docs/EXAMPLES.md), printed by a command you can run yourself.

![System — nine services and where data flows](docs/img/system.svg)

## From an idea in words to paper trading
Write down when to buy and when to sell, in any language. What comes out is a script you can read, a test built to reject it, and a paper account only if it survives and you say yes.

New here? [docs/GUIDE.md](docs/GUIDE.md) explains it with pictures, [docs/JUDGING.md](docs/JUDGING.md) how a rule is judged.

![A strategy from file to verdict: the rule in Pine, the command that tests it, the checks it failed, and the screen that shows what it waits for on paper](docs/img/tour.gif)

| Step | What happens |
|---|---|
| 1. Write | A file `<name>.idea.md` in the folder `strategies`: a name, the market, the bar length, and your rule in a few sentences |
| 2. Turn into code | `at-lab write <name>`: a language model writes a Pine script, once. What it had to decide by itself stands in the comments at the top. Read it and change it like any other script |
| 3. Try to break it | `at-lab data --fetch …` gets the prices, `at-lab judge <name> …` tests: higher costs, entry one bar late, the last two years alone, the best trades taken out, the same trades at random times, a look into the future. Every try for the same idea is counted and makes the limit stricter. The last year of prices stays closed until all else has passed, and is opened once |
| 4. Trade on paper | Only after you switch it on. The program that trades it is the one it was tested with, and its paper trades are compared with a replay |

Expect most ideas to fail step 3. That is what it is for: writing strategies has become easy, and with it finding ones that only look good by chance. A pass means "not refuted", not "makes money", and the model may have learned from the very years the test covers.

A second form, `<name>.llm.md`, lets the model decide every four hours by your text. Its past cannot be tested cleanly, so it never sends an order, not even on paper: it only keeps a record of its own, going forward.

How to use both: [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md), section 3.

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
| `rust/at-lab` · `at-pine` | Strategy-candidate testing · Pine and Python to Rust |
| `strategies/` | Strategies as files, one Pine or Python file each |
| `rust/at-ops` | Tests · settlement · deploy · checks |

## Try it
Needed: Docker. No keys, no account.
```bash
docker compose -f compose.demo.yml up --build
```
Then open `http://127.0.0.1:8000/app/`. The first build takes a few minutes. It fetches the daily and 4-hour bars of BTC and ETH from Binance's public addresses (they do not answer from every country), judges them with the example strategy at once and at every daily close (00:00 UTC), and trades on paper only. The Pine and the Python sample trade next to it, from their next own signal on. An empty list of holdings means the price is below its average. Other port: `DASH_PORT=8017` in front. Remove everything it stored: `docker compose -f compose.demo.yml down -v`.

### What would the samples have earned?
```bash
docker compose -f compose.demo.yml run --rm samples
```
Three strategies, written in Pine, Python and Rust, over the whole history of BTC and ETH on two exchanges, costs included. It prints the return of a year, the deepest fall and what just holding the coin gave, then the verdict of a test that is built to reject. The first time it builds for some minutes, then it takes two or three. The code, the output and how to read it: **[docs/EXAMPLES.md](docs/EXAMPLES.md)**. Ten more rules in Rust are listed there too, from bands to the calendar; none of them passes the test.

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
**As a file, to test an idea:** put one Pine or Python file in `strategies/` (samples: `sma_trend.pine`, `pullback.py`), build, and `at-lab plugins` lists it; `at-lab <name>` measures it and `at-lab judge <name>` gives a verdict. Header and commands: `docs/DEVELOPMENT.md` section 3. A general engine can then trade it on paper: switched on in the config, never by itself.

**As an engine that trades on paper:** write its engine file next to `rust/at-engines/src/directional.rs`, add one record to the table in `rust/at-engines/src/registry.rs` (id, label, legs, config translation, live and replay builders, data feed, judgement rule, chart plan), and give it a section in `config.yaml`. Nothing else names a strategy — `rust/at-engines/tests/house_rules.rs` checks that strategy files hold no symbol names and never write the ledger.

## From Pine to Rust
Trading ideas are mostly shared as Pine, TradingView's language. The program converts such a script to Rust while it is being built, and tests and paper trading run the same converted code.

```
first (until 2026-12-26):   Pine → Python → Rust
now:                        Pine → Rust,  Python → Rust
```

**Why Python came first.** Both converters were written for this project, and the first half can be used by itself: [pine2pyne](https://github.com/nsjokt/pine2pyne). What ran the Python is [PyneCore](https://github.com/PyneSys/pynecore), an open-source Pine runtime by PyneSys (Apache-2.0). That gave a right answer to hold the Rust code against, and a difference showed which half of the way was wrong. The first strategy was moved like this until every trade was the same.

**Why Python is gone as a step.** The direct converter gave the same decisions as the older route on every bar of the five test series. After that the step in the middle was one more place for mistakes, and a second language to install and keep up to date.

**Why it is back as a way to write.** Many people know Python and not Pine. A strategy file may be written in either; both become the same tree inside the converter, and from there on there is one way. Nothing is run by Python.

**What it brings:**
- **One source.** The Pine file stays the original: open it in TradingView, change it there, build again. Nobody copies rules by hand, which is where our own earlier hand-made version differed from the original.
- **The test is what trades.** Backtest and paper trading run the same code, not two versions of one idea.
- **It refuses instead of guessing.** Pine it does not know, or that could look into the future, stops the conversion with the line number and the reason.
- **Fast and small.** Replaying about seven years with four engines of one strategy took 53 s and 399 MB in Python, 0.23 s and 38 MB in Rust (measured 2026-12-22, together with better data lookups).

The limits: not all of Pine is supported, and conversion only makes sure the rules are the same. It says nothing about whether they make money.

## Where it came from and where it goes
![The way here in eight steps, from the first Python version to testing the judge itself, and what is open](docs/img/journey.svg)

What was learned on the way, and what will not be done: [docs/ROADMAP.md](docs/ROADMAP.md).

## Documentation
| Document | Read it for |
|---|---|
| `docs/GUIDE.md` | **Start here.** How it works in plain words, with pictures: who does what, putting in a strategy, the screens, what happens when something breaks |
| `docs/JUDGING.md` | How a strategy is judged: every check in plain words, choosing which decide, adding one |
| `docs/ARCHITECTURE.md` | Structure: services, crates, the path of one bar, order states |
| `docs/PRINCIPLES.md` | Invariants, what we aim for, what we avoid |
| `docs/DEVELOPMENT.md` | Commands, where to change what, the change procedure |
| `docs/EXAMPLES.md` | Three small strategies from the file to the returns, and ten more rules in Rust |
| `docs/ROADMAP.md` | Where this came from, what we learned, what comes next |
| `docs/README.md` | Documentation index |

Design documents from before 2026-12-28 are in Korean. Everything else is in English; the screens can be switched to Korean.

## Related project
**[pine2pyne](https://github.com/nsjokt/pine2pyne)** converts Pine Script (v4, v5, v6) to Python that runs in PyneCore, on your own computer. It came out of this program and was the first half of its way from Pine to Rust. Take it when you want a TradingView script in Python; this program itself no longer needs it, and reads most of what it writes as a strategy file.

## Notices
- Built by one person for their own use. Running a crypto trading bot with other people's money may fall under Virtual Asset Service Provider (VASP) regulation in South Korea. Past performance does not guarantee future results, and paper results do not show how real orders would fill.
- This is not investment advice. Users are responsible for their own losses (`LICENSE` = MIT, no warranty).
- Market data and the ledger (most of `data/`) are not in the repository. Tests that need data do not run without it (`.github/ci-rust.sh` filters them out).
- Report security problems through GitHub's private vulnerability reporting, not a public issue.
- Third-party code: charts use TradingView lightweight-charts (Apache-2.0). Not affiliated with TradingView; its name and Pine Script are used only to say what this works with.
