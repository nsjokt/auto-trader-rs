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

`at-ops` is `rust/target/release/at-ops`. The last line of a command is the verdict (not for `settle`, `wait`, `lock`); the exit code is 0 or 1.

| Goal | Command |
|---|---|
| Chosen Rust tests: why they fail, and a fail when none ran | `at-ops lock at-ops test at-lab --tests sim [part of a name]` — look at the passed count |
| All Rust tests | `at-ops lock at-ops tests` |
| Before a deploy: tests → settlement → diff against the previous settlement | `at-ops lock --first at-ops gate` |
| UI checks | `cd webapp && npx tsc --noEmit && npx vitest run` |
| Same conditions as CI, before a push | `bash .github/ci-local.sh` |
| After a push: did it arrive, did GitHub's tests pass | `at-ops ci` |
| Does a test really bite? | `at-ops mutate tests/mutations/<list>.yaml --tests <names>` |
| Deploy and verify, unattended | `at-ops ship all`: screen tests → gate → rehearsal of the closes → waits for a quiet moment → release → status → screen check. Stops at the first step that does not end well. One service only: `at-ops lock --first at-ops release <service>` |
| Is every screen in the chosen language? | `at-ops screen --lang` |
| What is running, what is wrong | `at-ops status` · `at-ops logs 15m` · closed trades: `at-ops closed 7d` · what the fills cost against the market: `at-ops costs` |
| Rehearse a bar close | `at-ops lock at-ops clock daily` · stock sessions, one rehearsal per market with a registered symbol or an engine: `at-ops lock at-ops clock stocks` · everything: `clock all` |
| A separate working copy | `at-ops tree add <folder>` (from the last commit of main, uncommitted edits stay behind) · remove with `at-ops tree rm <folder>` |

Heavy commands go through `at-ops lock` so only one runs at a time. `at-ops ship` and `at-ops mutate` take their own turns and are not wrapped in `lock`. A gate that found differences leaves `results/gate/differences.txt` and keeps comparing with the settlement before the change until the difference is gone or the file is deleted (= it was looked at and is meant).

## 3. Where to change what

| Task | Where | Also required |
|---|---|---|
| Try a new strategy idea in Rust | A candidate file in `rust/at-lab/src/candidates/` (signals only; samples: `channel.rs` and ten more, see [`EXAMPLES.md`](EXAMPLES.md)) and its two lines in `mod.rs` | Measure with costs via `at-lab`, verdict via `at-lab judge`. Write the pre-registration first |
| Put in or take out a strategy as a file | `strategies/<name>.pine` or `strategies/<name>.py`, see below. Three samples with their results: [`EXAMPLES.md`](EXAMPLES.md) | `at-lab plugins`, then the same verdict path as any candidate |
| Put in a strategy written in words | `strategies/<name>.idea.md` (the model writes the Pine file) or `strategies/<name>.llm.md` (the model judges by the text), see below | `at-lab write`, `at-lab plugins` |
| Try someone else's Pine script without committing it | `at-lab import` | Same verdict path as any candidate |
| Fix a bug in a live strategy | `rust/at-engines/src/<strategy>.rs` | Failing test first · settlement diff before and after · mutation check |
| Add a config key | `config.yaml` and its reader in `rust/at-engines/src/spec.rs` | `house_rules.rs` fails if the code does not read the key |
| Change shared entry, exit or guard behaviour | `rust/at-runtime/src/` | Trade-by-trade equality for every engine (`at-ops gate`) |
| Add a scheduled job | `JOBS` in `rust/at-jobs/src/sched.rs` | A timetable test; the job runs as a child process |
| Add a web route | The `ROUTES` table of the right file in `rust/at-web/src/` | Write routes only set switches or queue requests |
| Add a screen or widget | `webapp/src/` | A vitest test; `at-ops screen` and `at-ops screen --lang` |
| Add a screen language | One file in `webapp/src/i18n/locales/`, see below | `i18n.test.ts`; `cargo test -p at-ops --test pack` |
| Register an indicator for LLM research | `config/llm_trials.yaml` | `at-lab llm check` |
| Add a market (exchange or country) | A file in `rust/at-data/src/venue/` and one line in the list in `rust/at-data/src/venue.rs`; a new address also needs its limit in `door.rs`. A country answers what is listed below | The compiler asks for every answer; `rust/at-data/tests/markets.rs` checks the contract and wants a sample answer. Two stock markets of one source share its door and quota. Then register symbols in `config/instruments.yaml`: that alone gets them collected, listed in the stock chart and rehearsed by `at-ops clock stocks` |
| Extend a stock market's holiday table | The table in the market's file (Korea: `rust/at-data/src/venue/kr.rs`), see below | Before the last known day. `marketdata` alerts from 30 days ahead; after that day nothing new is stored and the series counts as late |
| Add a provider of daily bars, or a second source for the closes | One file in `rust/at-data/src/source/`, its line in `rust/at-data/src/source.rs`, its limit in `door.rs`; a market chooses it | No other file names a provider or a country (`rust/at-data/tests/markets.rs` lists the few exceptions with the reason). `at-ops clock stocks` fills only answers in Yahoo's shape: another source needs its shape there |
| Correct a wrong daily bar of the source | `config/corrected_bars.txt`, see below | A second source; the series that is already stored has to be rebuilt |
| Add an outbound request | Through `rust/at-data/src/door.rs` | Tests for an error answer, an empty 200 and a short answer |

The strategy is separate from the symbol: symbols, reference symbols and exclusion lists are config, never code.

### A strategy as a file

One file in `strategies/` is one strategy. The file is the registration: no list is edited and no generated code is committed.

```bash
mkdir -p strategies/private && cp my_rule.pine strategies/private/     # put in (strategies/ itself is public)
(cd rust && cargo build --release -p at-lab)
rust/target/release/at-lab plugins                                     # every file and what is known about it; exit code 1 if one is refused
rust/target/release/at-lab data --fetch --venues binance,upbit --markets spot --targets BTC,ETH --tfs 1d      # the bars, from the first one the exchange has
rust/target/release/at-lab my_rule --venues binance --markets spot --targets BTC,ETH --tfs 1d
rust/target/release/at-lab judge my_rule --venues binance,upbit --markets spot --targets BTC --tfs 1d
rm strategies/private/my_rule.pine                                     # take out, then build again
```

The samples are `strategies/sma_trend.pine` and `strategies/pullback.py`. The file is Pine v5 or v6 as TradingView runs it, or Python as described below, with a header: the comment lines at the top (`//` in Pine, `#` in Python), one `key: value` each, ended by the first blank line.

| Key | Value | Needed |
|---|---|---|
| `name` | The file name without its ending: lower-case letters, digits, `_`; not the name of an engine, a candidate, a config section or an `at-lab` command | always |
| `what` | One line for a beginner | always |
| `market` | `spot`, `perp`, or `equity` (stocks: daily bars only, for tests only — no paper trading) | always |
| `interval` | `1h`, `2h`, `4h`, `8h` or `1d` | always |
| `long`, `short`, `exit` | When an `indicator()` buys, sells and closes: a plot name, `plot>number`, `plot<number` or `plot>plot2` | `indicator()` only: `long` or `short`; with only one of them also `exit` or `hold` |
| `hold` | Close after this many bars | see above |

**In Python.** The file is translated like a Pine file, never run by Python, so no Python has to be installed and nothing can be imported. It uses Pine's own names (`close`, `ta.rsi`, `strategy.entry`, `input.int`) in Python's grammar, the form [PyneCore](https://github.com/PyneSys/pynecore) scripts have: most of what [pine2pyne](https://github.com/nsjokt/pine2pyne) writes from a Pine v6 script goes in as it is.

| You write | It means |
|---|---|
| `x[1]` | The value one bar ago |
| `n: Persistent[int] = 0` | Keeps its value from bar to bar (`var` in Pine). Every other variable starts anew on each bar |
| `if`, `elif`, `else`, `a if c else b`, `and`, `or`, `not`, `+=` | As in Python |
| `for k in range(a, b, step)`, `while`, `break`, `continue` | As in Python: the end is not reached. The step is a number written out |
| `def f(x): … return y` | As in Python, also with a `return` in the middle, but not inside a loop. Each place that calls it has its own memory, as in Pine |
| `a, b, c = ta.macd(close, 12, 26, 9)` | Several results at once. `ta.macd(…)[0]` does not work: `[0]` is a bar |
| `%` | As in Pine: the sign of the left side |
| `strategy("title", default_qty_type=strategy.percent_of_equity, default_qty_value=10)` | The size of an order, as in Pine. Write it (see "Size" below). `indicator("title")` makes it an indicator, with `long`, `short`, `exit`, `hold` in the header |
| `from pynecore…`, `@script.strategy(…)` over `def main(…)`, `"""@pyne"""` | Accepted and not needed |

Refused with the line and what to write instead: every other `import`, classes, lists and dictionaries in Python's own brackets (`array.new_float()` works), `lambda`, `try`, `with`, `print`, f-strings, `**`, `//`, `a < b < c`, and a variable that may have no value where it is read (set it before the block).

Refused because it would quietly mean something else than in Python: `x == None` (write `na(x)`), a default that is worked out or can change (`def f(x, n=ta.ema(close, 3))`, pass it in the call), a name defined twice or used above its `def`, a `def` called `abs`, `max`, `min`, `len`, `range` or `enumerate`, `x.remove(v)` on an array (write `array.remove(x, place)`), a variable called `na`, and a call with keyword arguments of which one changes an array or sends an order and another is worked out too.

**Size.** Give `strategy()` a `default_qty_value` well under 100, in both languages. Without it TradingView's rule holds: an order takes all of the capital, and when the next bar opens a little above the close it cannot be paid for and is left out. The script then misses trades that the paper engine makes, and the check "same as the paper engine" fails. The number has no effect on the returns `at-lab` prints or on the size on paper.

**Stocks** (`market: equity`, exchanges `us` and `kr`, `1d` only): the bars come from the copy of the quote store (`data/market_snapshot`, made once a day by the running service). Prices are without splits and dividends, so holding through one earns what it really earned. A trading day without a bar stops the cell and is named (KODEX 200 has 16 such days and cannot be measured). A halted day (volume 0) is seen by the signal but nothing fills on it. Korea's tax on sales is in the cost; ETFs pay none in reality, so theirs come out too low.
A script that buys with all of its capital (`default_qty_value = 100`) loses most entries on stocks: TradingView cancels an order that opens above yesterday's close for lack of money. Write 10; `at-lab` measures with the whole capital anyway.

A `strategy()` uses its own entries and exits and takes none of the last four keys. Another market or interval than the header's is "not for it", never measured.

Two rules keep luck from looking like skill:

- **The last year is closed.** `at-lab <name>` and `at-lab judge` measure up to one year before today. When everything else has passed, the verdict opens that year, once for an idea, and writes the result down.
- **Which checks decide is a file**, [`config/judge.yaml`](../config/judge.yaml): a line there puts a check into the verdict, `false` or no line takes it out, a number sets its limit. `at-lab checks` lists every check and every set. What does not decide is still measured and shown, for reading. Five checks and the closed year decide in every set. Change the set before a candidate is measured, never because of its result; `at-lab judge … --checks <set>` shows what another set would say, opens no closed year and is no verdict. A new kind of check is one entry in `rust/at-lab/src/checks.rs`, its words in `webapp/src/components/Verdicts.tsx` and a line in the file.
- **Is it luck, and is it over?** Two checks ask that of what is left after the share of just holding the market (a rule that only buys looks skilled in a market that rose): how sure the result is better than the luckiest of that many useless tries (deflated Sharpe ratio, 99%), and how sure the last year seen still earned (80%; for the closed year 70%).
- **One more number to read beside the verdict**, no part of it: how often the best parameter set of one half of the time is among the worse ones in the other (probability of backtest overfitting, 50% = coin toss).
- **Three more**, also only to read. *The past typed in*: the rule is asked again with all prices times four and with all dates a year and a half later; a rule that says "not in 2022" or "buy below 16,500" reads no future bar, so only this shows it (a rule about months or round prices differs honestly). *Days instead of trades*: thirty coins bought on five days are five events; the result without the best two days stands next to it. *Take-profit traded through*: what is left when a touch is not enough to be filled.
- **The judge is tested too.** `at-lab calibrate` lets it judge rules that enter by dice and prices whose direction was tossed anew (every pass is a mistake), then the same prices with a trend of known size in them (every miss is one): how often each check, and every set of them, is wrong. What came out on three pairs of coins, daily bars, 1000 tries each: useless rules pass in 0 to 0.4%, a strong planted trend is found in 11 to 66%, depending on the rule and the coins, one that is over passes in up to 8%. On a single coin even a strong one is found in less than 7%. So a "fail" on few coins is weak evidence.
- **A condition that was never true is named.** For a strategy file the verdict lists the conditions that were false on every bar, apart from those that could not be told because a value was missing. Look there first when there are few trades or none.
- **A bundle (`BTC+ETH+SOL`) has a purse for each symbol.** The table below the cells shows the same trades out of one capital, with equal shares and with equal swings. It is for reading: the verdict keeps the purses.
- **Bars are checked before they are used.** A cell stops at times out of order, odd values, a step of 2 to 1 or more between two bars (a new unit, or another coin's data), and a missing bar nobody asked the exchange about. `at-lab data --fetch` asks: what the exchange has is stored, what it does not have either is written to `data/holes.json`, and the table then says how many are missing. The fetch of `at-ops settle` looks for the same in its hour and day bars, and for stored values that changed; it says so at its end and goes on.
- **In a fresh download no verdict says pass:** without a settlement (`results/settlement`) the correlation with the running strategies is unknown, and unknown is no pass.
- **On the web:** every verdict also goes to `reports/judge/` and is shown under Tests, check by check. Its trades and the bars it was tested on go to `reports/judge/trades/` and are drawn on a chart there (the newest 20,000 bars of a symbol, nothing of the closed year). The screen only reads.
- **Every try counts.** Each parameter set, symbol group, interval and market ever measured for an idea raises what a result must show to be better than luck. The book is `results/lab/trials.jsonl`; do not delete it. `dip`, `dip2` and `dip_v2` are the same idea, so name a changed version that way.

States in `at-lab plugins`: `refused` (with line numbers and reasons) · `ready` · `judged <verdict> <day>` · `changed since the judgement` (the file was edited after it was judged) · `unknown` (a result file is there and cannot be read). It reads `results/lab/<name>/`, so a judgement written elsewhere with `--out` is not shown.

- A refused file never breaks the build. Each file is converted in a process of its own and compiled on its own before it joins the crate; `cargo build` shows the refusals as warnings.
- **A file never names a symbol.** Refused: a text in the symbol place of `request.*` or `input.symbol`, and a text shaped like `EXCHANGE:SYMBOL` or `ABCUSDT`. `house_rules.rs` also looks for the bare coin names of the config. Neither sees a stock ticker elsewhere in the text, nor a name put together while running or passed through a variable; a script that asks for another symbol's bars that way stops with that reason.
- Being in the folder makes a file a candidate. It trades on paper only after the steps below.

**From the file to paper.** Every usable file is also a registered strategy, switched off. One general engine trades them all (`rust/at-engines/src/plugin.rs`): one engine per coin, spot or perpetual on Binance, leverage 1.

1. `at-lab plugins`: the last column says whether the engine can trade the file, and why not. It cannot when the script calls `strategy.order`, enters at a limit or stop price, closes a part, trails a stop, or adds to a holding (`pyramiding` above 1). Such a file can still be judged.
2. `at-lab judge <name>` has one more row for a file, "same as the paper engine": the engine is replayed over the whole history next to the script. Both must hold the same from and to the same bars; a difference fails the judgement and the first ones are named.
3. Rehearse it: write the config of step 5 into a file and run `at-ops lock at-ops clock daily with=<file>` (`bar2h` for shorter bars). Only the copy's config changes.
4. Ask the user. A pass is not a permission.
5. Switch it on. Nothing here is guessed; what is missing or misspelt stops that engine and is told.
```yaml
my_rule:                    # in config/private.yaml for a private file
  enabled: true
  coins: [BTC]              # optional: max_position_pct (1.0) · catastrophic_sl_pct (0.20) · emergency_stop (true) · drain_only · start_date · end_date
isolation:
  sleeves:
    my_rule: {deploy_frac: 1, wallets: {binance: {asset: USDT, seed: 1}}}      # a perpetual: futures instead of binance
strategy_weights:
  my_rule_btc: 0.05         # share of the capital, one line per coin
```
   Market and interval are in the file; writing another one here is an error, and so is any key the engine does not know (inputs of the script are edited in the file).
6. Two lists are not read from the table: the `--specs` line of `docker-compose.yml` (`/app/data/rust/my_rule_binance_btc_1d.spec.json`) and the bars to collect in `config/instruments.yaml`. `public_strategy.rs` fails and names the missing line.
7. `at-ops gate`, then deploy.

What the engine does with the script:
- It runs the script over every stored bar at each bar close and takes the position it would hold after the next open. In only at the open where the script opens; a missed one (no order book, risk limit, pause, restart) is not made up. Out whenever the script is flat or on the other side. On spot a short means flat.
- **The size is the engine's**, not the script's: its order quantity, compounding and commission are ignored. A script that asks for more than its own margin allows stops trading in the script itself, so give `strategy()` a small `default_qty_value`.
- The script's stop and limit for the whole position are watched between bars and move only at bar closes. Next to them hangs an emergency stop, 20% from the entry unless the section says otherwise: the default `directional` has. The nearer one counts. `emergency_stop: false` takes it away (`on`/`off` are refused, like for every switch): then only the script's own stop is watched, and a script without one holds until it says otherwise. It applies from the next start, to what is already held too. A perpetual is always watched for liquidation.
- A script that stops (another symbol, an error) or does something the engine cannot do is a fault of that engine alone. What it holds keeps its stops.

**Back.** `enabled: false` (or `drain_only: true`): no new entries, and the script still closes what is held; the engine rests when it is flat. Take the file and its `--specs` line out only then. If the file goes first, the engine still starts, watches the stop and sells at the next bar close with the reason `script_gone`; a section left on without its file is an error at every start and in the settlement, and the other engines go on.

**Never edit a file that is switched on.** An edited file is another strategy under an old name: give it a new name and judge it again. The settlement notices the edit and runs everything anew, but the ledger keeps the trades of both.

Not seen before it happens: what a script does with bars that have not come yet (a rare branch that adds or trails), and the exchange's own price step, which is guessed from the bars.
- The public copy carries the two samples only: the check of the public export fails on any other file directly in `strategies/`.

### A strategy in words

Two more forms go into the same folder. Both start with the same four header keys, written plainly, then an empty line, then the text in any language:

```
name: dip_in_uptrend
what: buys a short dip while the daily trend is up
market: spot
interval: 4h

Buy when the daily close is above its 50-day average and the RSI comes back above 30.
Sell above 60, or 5% below the entry.
```

| File | What the model does | What comes out |
|---|---|---|
| `<name>.idea.md` | Writes the script **once** | `<name>.pine` next to it, from there a strategy file like any other: judged, rehearsed, put on paper after asking |
| `<name>.llm.md` | Judges BTC, ETH and SOL **every four hours** by the text | A virtual ledger of its own. Never an order |

**`.idea.md`**: `at-lab write <name>`, then read the script before judging it.

- One call of the subscription's model (Opus). If the converter refuses the script, one more with the reasons. Refused twice = nothing enters the folder, the last script is in `results/lab/<name>/`.
- Where the description leaves something open, the model decides and says so in the comments at the top of the script. Read these lines first. If one is wrong, say it in the description, take the script out and write it again.
- An existing script is never overwritten. `at-lab plugins` tells when a description has no script yet, or was edited after its script was written.

**`.llm.md`**: only `market: perp` and `interval: 4h`, because the ledger behind it knows no other. The text says when to go long, short or stay flat, from what the model is shown: 4-hour and daily bars, funding, open interest, long/short ratio, the Fear & Greed index, headlines. It chooses between two fixed exits (trend: stop 3%, trailing 2% after +3%, 72 h; revert: stop 2%, target 2%, 24 h).

- Switch on by name in the config: `llm_ledgers: [my_words]` (for a private file in `private.yaml` in the folder `config`, which you make yourself), then build and deploy. A name without a file, or a refused file, fails the job and is told.
- The job `livejudgefiles` runs 22 minutes after the start of the four fixed ledgers. **All files switched on are asked in one call** (Sonnet; ten at most), six calls a day however many there are. The price: the instructions stand in one prompt. The model is told to judge each by itself, and `asked_together` in every record says which ones stood there, so a change of the set can be seen in the results.
- A failed call is a failed cycle of every file, never "flat". No other model steps in.
- The ledger is `data/live_judge_file_<name>/`, shown with the other LLM ledgers. Take the name out of the config to stop it; the record stays.
- How would it have done before? `at-lab words <name> --from 2024-01-01 --to 2025-12-31 --every 1d` tells how many calls that takes (34 for two years, many moments go into one call) and calls nothing; `--calls 34` asks and works out the result with the ledger's own exits, costs and funding. It is a measurement and not a verdict: names and dates are hidden, headlines and open interest are missing, and the model may remember the years it was trained on. Needs `at-lab llm data` once.
- Never edit a file that is switched on: give the new text a new name. Every record keeps the hash of the text it was judged by.

### What a country has to answer

A stock market is one file in `rust/at-data/src/venue/`. Besides the names every market has, `Stocks` asks for (nothing has a default, so what is left out does not compile):

| Method | Answer |
|---|---|
| `calendar()` | Sessions (open and close of a day), the market's own date, how long after the close a bar is final, the last day the holidays are known for |
| `country()`, `currency()`, `zone()` | The name in messages, the currency and the time zone the source must report |
| `late_ms()` | How long the absence of a final bar is still normal |
| `source()` | Who gives the daily bars: a provider in `rust/at-data/src/source/` (Yahoo serves both countries) |
| `second_source()` | Who else knows the close, and the largest difference that still is the same price, in the market's currency. `None` is written out when nobody is asked (the US) |

A second source must give the close of the **regular session as traded that day**. Check that before choosing one: Naver's daily bar does not (evening trading of another exchange is in it), its minute bars do.

### A close that differs from the second source

Once a session's bar is final and stored, `marketdata` compares its close with the second source (`rust/at-data/src/compare.rs`). It never changes a bar and nothing waits for it. The last ten sessions are in `/status` under `second_source`, and a difference or a dead check turns the market-data line of the health panel yellow.

| Outcome | Meaning | Alert |
|---|---|---|
| `equal` | Within the market's tolerance (Korea: 1 won). A day in `config/corrected_bars.txt` is compared with its corrected close | none |
| `different` | Both prices are shown | one, with both prices |
| `not compared` | `why` says the reason: an error, an empty answer, no price at the minute of the close, another unit after a split, no stored bar. It is asked four times that evening (after 10, 40 and 160 more minutes). A day the service slept through is asked for too, but the second source keeps minutes for some days only | none for a day; one when five sessions in a row could not be compared, because then the check itself is dead |

After an alert about a difference:

1. Find the published close of that day (the exchange, or the news of the evening). The second source can be the wrong one.
2. If the stored close is wrong, add the day to `config/corrected_bars.txt` and rebuild the series as described below. After the next start the day counts as equal.
3. If the stored close is right, nothing has to be done: the same day is not told again, and it leaves the list after ten sessions.

After an alert that the check is dead: read `why`. If the address or the shape of the answer has changed, correct the provider's file; until then nobody looks for wrong closes.

### Extending the Korean holiday table

US holidays follow rules and need no table. Korean ones do not, so once a year (the exchange publishes the next year's days around the turn of the year):

1. Add one line to `CLOSED` in `rust/at-data/src/venue/kr.rs`: every weekday the exchange is closed. Sources: the holiday notice of the Korea Exchange (global.krx.co.kr or its press releases in the news), and the government calendar for public and substitute holidays. The exchange also closes on the last weekday of the year, which the government calendar does not list.
2. Add the college-exam day to `EXAM` (the third Thursday of November as a rule; the education ministry announces it). If it is only expected, add it anyway: a normal day taken for a late one costs an hour, a late day taken for a normal one stores an unfinished bar.
3. A holiday decided at short notice (an election, a temporary holiday) goes into the same line. If it was forgotten, the missing bar is reported as late; a day wrongly listed as closed is reported when the source shows trades on it.
4. Correct the expected days in `rust/at-data/tests/kr.rs` and add the new `Kr calendar <year>` lines to `rust/at-data/tests/data/markets.golden`; the other lines must not change.

### Correcting a daily bar

The source of the stock bars (Yahoo) has wrong, empty and missing days. New ones are found by the comparison above. `config/corrected_bars.txt` holds the right ones; `marketdata` lays them over every answer before the daily file and the store are written (`rust/at-data/src/corrected.rs`), so both hold the same bar.

1. Add one line, in order of days: `instrument day | open high low close volume | what the source gives now, or - | where the right values are from`. Prices and volume are those **traded on that day**: before a later split multiply today's price by its ratio and divide the volume by it. From 2026-03-27 on a Korean bar needs the address of a published close, because Naver's daily prices contain the evening trading of another exchange since then.
2. Run `cargo test -p at-data --test corrected`: it checks the format, the sessions, the price steps and the number of entries per year (extend that line). A line that cannot be read stops the collection of all stocks with an alert at the start; coins go on.
3. The adjusted close follows from the neighbours of the same dividend period. An entry does nothing once the source gives the same bar. If the source gives a third value, the entry stays in force and `marketdata` alerts once: look at the day again.
4. After the deploy the daily file is corrected at its next writing. **The store is not**: a stored bar is never overwritten. If the day is already stored (or was passed over), rebuild the market's stock series. Example for Korea, outside its trading hours:
   - `docker compose stop marketdata`
   - `docker compose run --rm --no-deps --entrypoint sh marketdata -c 'mv /app/data/market/kr/equity /app/data/kr_equity.old && mv /app/snapshot/market/kr/equity /app/snapshot/kr_equity.old'` — the copy outside the volume has to go too: it never replaces a file it has and would keep the old bars.
   - `docker compose up -d marketdata`. The empty series are filled from 2017 on by the first answers.
   - Compare a corrected day and the number of days in the chart, then delete the two `kr_equity.old` folders. To go back, stop, move them to where they were, start.

A bar that is malformed in itself (a close outside the day's range, an empty or zero price) and has no entry is left out of the store and the file after 30 days; until then the store waits for it and the file shows it.

### A screen language

Copy `webapp/src/i18n/locales/ko.ts` to `<code>.ts`, change `name`, translate the values; the menu lists it by itself. `text` = what the screens say, `server` = what the server writes (`{1}` … are its variable parts, any order). The sentences only private strategies write have a second file of the same name under `src/private/locales`. A strategy's name in that language goes into its registration (`about`). A missing `server` entry is shown in English; `npx vitest run src/i18n` names the missing `text` entries.

When a server message is added or reworded, change the packs too: `cargo test -p at-ops --test pack` names the entries that no longer match. A new message without an entry is not reported.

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

- **Language**: new documents are written in English. Documents dated before 2026-12-28 are in Korean and stay as a record. Code comments are in English.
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
