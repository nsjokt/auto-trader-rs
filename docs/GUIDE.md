# Guide: how it works and how to use it

For everybody who has not read the code. Nothing here needs an account, a key or real money: the program trades with pretend money at real prices, and it has no way to send an order to an exchange.

1. [The idea in one picture](#1-the-idea-in-one-picture) · 2. [Who does what](#2-who-does-what) · 3. [What happens when a bar closes](#3-what-happens-when-a-bar-closes) · 4. [Start it](#4-start-it) · 5. [Put in your own strategy](#5-put-in-your-own-strategy) · 6. [The screens](#6-the-screens) · 7. [When something breaks](#7-when-something-breaks) · 8. [Words](#8-words)

## 1. The idea in one picture

![The way of an idea: write, read, test, decide, trade on paper](img/idea.svg)

You write down when to buy and when to sell. The program tests that rule on years of old prices and tries hard to prove it wrong. What is left may trade with pretend money, if you say so. From then on the trades it makes are compared with what the test would have done, because a test that does not match reality is worth nothing.

## 2. Who does what

![Who does what: collector, price shelf, trader, stand-in, the book, and the screens](img/office.svg)

The program is not one big program but nine small ones. That sounds like more trouble and is less: when one stops, the others keep working, and each can be understood alone. Picture a small office:

| Who | Name in the code | What it does, and what it never does |
|---|---|---|
| The price collector | `marketdata` | Asks the exchanges for new prices, throws out broken ones, puts the rest on the shelf. Nobody else writes there |
| The trader | `rustbot` | Decides at the end of each bar and watches the stops in between. All strategies sit here, each with a purse of its own, so that one cannot spend another's money |
| The stand-in | `rustguard` | If the trader has been silent for 45 seconds, it takes over what is held: it sells when a stop is hit and buys nothing. When the trader is back, it steps aside |
| The front desk | `rustdesk` | Watches the account, sends alerts |
| The screens | `dashboard` | Show what is in the book. They never trade: a button only leaves a note that the trader reads |
| The calendar | `scheduler` | Starts the daily jobs: reports, backup, comparing trades with the test |
| The messenger | `messenger` | Alerts on your phone |
| Two more collectors | `liqcollector`, `obcollector` | Gather data for research. Not in the picture, trading does not need them |

They do not talk to each other much. They share two places:

- **The price shelf**: files with all prices. Testing and trading read the same files, so they cannot disagree about what a price was.
- **The book** (the ledger): every order is written down *before* it is sent, every trade after it. Whoever starts again after a crash reads the book and goes on from there.

The demo runs only what trading and the screens need, without the stand-in. The same structure with file names: [`ARCHITECTURE.md`](ARCHITECTURE.md).

## 3. What happens when a bar closes

A *bar* is a span of time with its first, highest, lowest and last price. A strategy on daily bars decides once a day. At that moment:

1. **Wait a few seconds.** The last price of a bar still changes just after its end.
2. **Fetch and check.** An impossible bar (a low above its high, a price of zero, a bar from the future) is not stored. A missing bar is never made up.
3. **Sell first.** What is held is looked at before anything new is bought.
4. **Ask the strategy.** It sees finished bars only and answers buy, sell or nothing. Strategies cannot place orders themselves.
5. **Ask the limits.** Is there money, is the coin's share used up, has somebody pressed stop?
6. **Write it down, then fill.** The order goes into the book and is filled at the order book's real prices, a bit worse than the chart, with the fee.

Between two bars only the stops are watched, every few seconds.

A test runs through the very same steps with the same code. Only the clock is a different one.

## 4. Start it

You need [Docker](https://docs.docker.com/get-docker/).

```bash
git clone https://github.com/nsjokt/auto-trader-rs && cd auto-trader-rs
docker compose -f compose.demo.yml up --build                 # the first time takes a few minutes
```

Open `http://127.0.0.1:8000/app/`. Three sample strategies watch BTC and ETH. To see how the samples would have done, in a second window:

```bash
docker compose -f compose.demo.yml run --rm samples
```

Stop with Ctrl+C. Start over from nothing: `docker compose -f compose.demo.yml down -v`.

## 5. Put in your own strategy

**First choose how to write it.** All four end in the same test.

| You have | You write | Good to know |
|---|---|---|
| An idea in your head | `my_rule.idea.md`, a few sentences in any language | A language model turns it into Pine, once. Needs the Claude command line and a subscription. Read what it wrote |
| A script from TradingView | `my_rule.pine` | It stays the original. Not all of Pine is known; what is not is refused with the line |
| Python | `my_rule.py` | Written like Pine, in Python's words. No Python is run |
| Rust, and many versions to compare | A file in `rust/at-lab/src/candidates/` | For testing only |

**Then five steps.** They need Rust on your computer ([rustup](https://rustup.rs)).

1. **Put the file in the folder**, with a header that says what it is:
   ```bash
   mkdir -p strategies/private && cp strategies/sma_trend.pine strategies/private/my_rule.pine
   ```
   Change `name:` in the first lines to `my_rule`, then the rule. That is all: the file in the folder *is* the registration.
2. **Build and look.** Is it understood?
   ```bash
   (cd rust && cargo build --release --locked -p at-lab)
   rust/target/release/at-lab plugins
   ```
   `ready` is good. `refused` names the line and what to write instead.
3. **Get prices and measure.**
   ```bash
   rust/target/release/at-lab data --fetch --venues binance,upbit --markets spot --targets BTC,ETH --tfs 1d
   rust/target/release/at-lab my_rule --venues binance,upbit --markets spot --targets BTC,ETH --tfs 1d
   ```
   Each line says what a year would have brought, how deep it fell on the way, and what just holding the coin gave.
4. **Let it be judged.**
   ```bash
   rust/target/release/at-lab judge my_rule --venues binance,upbit --markets spot --targets BTC+ETH --tfs 1d
   ```
   Expect `fail`. What the checks ask and how to read them: [`JUDGING.md`](JUDGING.md).
5. **Trade it on paper**, if you still want to. It is switched on by name in the config, with a share of the money: [`DEVELOPMENT.md`](DEVELOPMENT.md), "From the file to paper".

To take a strategy out: `enabled: false` first, and the file only when it holds nothing any more.

## 6. The screens

Seven screens, the menu is at the top. English or Korean, top right.

**Home** answers three questions: is everything OK, how much have I made, what is it doing now. Everything else is folded away below. *Stop all new entries* stops buying at once; what is held keeps its stops.

![Home: three cards with the state, the result and what it is doing now](img/home.png)

**Strategies** shows one strategy at a time: what it does in a sentence, and *why it is not buying right now*, each condition with the value it has and the value it needs.

![Strategies: one strategy, its rule in a sentence and the condition it is waiting for](img/strategies.png)

**Chart** draws prices with indicators, your own lines, price alerts, and the trades of a strategy. *Replay* plays the past bar by bar.

![Chart: daily bars of BTC with moving averages, bands and volume](img/chart.png)

**Tests** lists every rule that was judged, check by check. Open one and its trades are on the chart.

![Tests: a judged rule with its trades on the chart](img/tests.png)

| Screen | What for |
|---|---|
| **Checks** | Is anything wrong: each program, each strategy, error lines of the last day. One strategy can be paused here |
| **Settlement** | What all running strategies together would have earned over the years. Empty until `at-ops settle` has run |
| **Assist** | Ask about your own numbers in plain words. An answer with a number that is not in the data is not shown. Needs the Claude command line |

Buttons that change something ask for a password you choose yourself: `CONTROL_TOKEN=…` in a file called `.env`.

## 7. When something breaks

Things will break. What matters is what happens then.

| What breaks | What the program does |
|---|---|
| A price does not come | That strategy does not decide. It never fills the gap with a guess. Stops go on with prices asked from the exchange directly |
| The trader stops | The stand-in takes over what is held within a minute |
| An order gets no answer | It is called *unknown*, asked about again and again, and never sent a second time. New buying stops while it stays unknown |
| A trade cannot be saved | The program stops and starts again from the book, rather than going on with a memory nobody wrote down |
| The whole account falls too far | No new entries, and an alert |
| A setting is misspelt | The program does not start and names the line. It never ignores it quietly |

The thought behind all of them: **not knowing is not the same as zero.** A screen that cannot read a number says so and does not show 0.

## 8. Words

| Word | Meaning |
|---|---|
| Paper trading | Trading with pretend money at real prices |
| Bar | A span of time (1 hour, 1 day) with its first, highest, lowest and last price |
| Spot · perpetual | You own the coin · a bet on its price that never ends and costs or pays a small fee every few hours (funding). Only with a perpetual can you earn from a falling price |
| Long · short | You earn when the price rises · when it falls |
| Entry · exit | Buying in · getting out |
| Stop | The price at which a losing trade is ended |
| Slippage | The difference between the price you saw and the price you got |
| Backtest, test | Running a rule over old prices |
| Deepest fall (drawdown) | How much was lost from the highest point on the way. −50% needs +100% to come back |
| Settlement | The test of all running strategies over all years, done again after every change |
| Parity | Do the paper trades match the test? |
| Engine | One strategy on one coin or group of coins, with its own purse |

## Where to go on

- How a strategy is judged, and how to change the questions: [`JUDGING.md`](JUDGING.md)
- Three samples with their results, and ten more rules: [`EXAMPLES.md`](EXAMPLES.md)
- Every command, and where to change what: [`DEVELOPMENT.md`](DEVELOPMENT.md)
- The structure with file names: [`ARCHITECTURE.md`](ARCHITECTURE.md)
