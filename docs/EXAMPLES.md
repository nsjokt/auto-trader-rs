# Three example strategies, from the file to the returns

Three small textbook rules, one in each language the program reads. They are here to show how things work, not to be traded: nothing was tuned, and all three fail the program's own test.

| Name | Language | File | Rule | Bars |
|---|---|---|---|---|
| `sma_trend` | Pine | [`strategies/sma_trend.pine`](../strategies/sma_trend.pine) | Hold while the close is above the average of the last 100 | 1 day |
| `pullback` | Python | [`strategies/pullback.py`](../strategies/pullback.py) | In a rising market buy a sharp dip; sell at the average, at a 5% stop or after 30 bars | 4 hours |
| `channel` | Rust | [`rust/at-lab/src/candidates/channel.rs`](../rust/at-lab/src/candidates/channel.rs) | Buy a new 20-day high, sell a new 10-day low | 1 day |

## The same kind of rule in three languages

Pine, as TradingView runs it. The comment lines at the top are the registration:

```pine
//@version=6
// name: sma_trend
// what: holds the coin while its daily close is above the average of the last 100 closes
// market: spot
// interval: 1d

strategy("Moving-average trend", default_qty_type = strategy.percent_of_equity, default_qty_value = 10)
average = ta.sma(close, 100)
if close > average
    strategy.entry("Long", strategy.long)
if close < average
    strategy.close("Long")
```

Python, with the same names. It is translated, not run by Python:

```python
# name: pullback
# what: buys a short dip while the longer trend is up; sells at the average, at a 5 % stop or after 30 bars
# market: spot
# interval: 4h

strategy("Pullback", default_qty_type=strategy.percent_of_equity, default_qty_value=10)
rsi = ta.rsi(close, 14)
if close > ta.sma(close, 200) and rsi < 30 and rsi[1] >= 30:
    strategy.entry("Long", strategy.long)
strategy.exit("Stop", "Long", stop=strategy.position_avg_price * 0.95)
if held >= 30 or close > ta.sma(close, 20):       # held: a small def in the file counts the bars
    strategy.close("Long")
```

Rust. A candidate only says on which bars to buy and to sell:

```rust
Signals {
    dir: (0..n).map(|k| i8::from(k >= up && b.c[k] > high(k))).collect(),       // 1 = buy at the next open
    exit: (0..n).map(|k| k >= down && b.c[k] < low(k)).collect(),               // true = sell at the next open
    ..Default::default()
}
```

Which one to take: Pine or Python for a rule you want to trade on paper later — a file is all it needs. Rust when a rule needs something the two do not have, or many parameter sets side by side; it is for testing only.

## Run them

With Docker alone, no keys and no account:

```bash
docker compose -f compose.demo.yml run --rm samples
```

Or in a checkout with Rust, from the repository folder:

```bash
(cd rust && cargo build --release --locked -p at-lab)
PATH="$PWD/rust/target/release:$PATH" sh config/demo/samples.sh
```

Both fetch the bars of BTC and ETH from Binance and Upbit, from the first one the exchange has, then measure and judge ([`config/demo/samples.sh`](../config/demo/samples.sh)). If Binance does not answer from your country, take `binance,` out of that file; the verdict then runs on Upbit.

## What came out

On 2 January 2027, without the lines about files. A line starts with the exchange, the market, the coin and the length of a bar; `base` is the set of parameters:

```
== sma_trend
pass binance/spot/BTC/1d base: 56 trades · +47.9% a year · deepest fall -64.1% · just holding +45.8% a year
pass binance/spot/ETH/1d base: 54 trades · +40.5% a year · deepest fall -74.5% · just holding +32.4% a year
pass upbit/spot/BTC/1d base: 50 trades · +49.3% a year · deepest fall -65.7% · just holding +50.7% a year
pass upbit/spot/ETH/1d base: 43 trades · +32.0% a year · deepest fall -71.6% · just holding +36.9% a year
verdict: fail · fail [concentration (10%, at most 10 trades), better than luck, still alive] · unknown [correlation with operation, the closed last year] · caution [concentration (20 trades)]

== pullback
pass binance/spot/BTC/4h base: 29 trades · +0.0% a year · deepest fall -34.8% · just holding +45.7% a year
fail binance/spot/ETH/4h base: 31 trades · -6.1% a year · deepest fall -49.4% · just holding +32.5% a year
fail upbit/spot/BTC/4h base: 35 trades · -1.3% a year · deepest fall -40.5% · just holding +50.5% a year
fail upbit/spot/ETH/4h base: 37 trades · -8.3% a year · deepest fall -53.5% · just holding +36.8% a year
verdict: fail · fail [slippage (0.4% round trip), slippage (0.3% per side), last two years (from the end of the data), concentration (10%, at most 10 trades), survivorship, exchange consistency, T2 yearly return without that year, better than luck, still alive, fill assumptions] · unknown [correlation with operation, the closed last year] · caution [concentration (20 trades)]

== channel
pass binance/spot/BTC/1d base: 39 trades · +51.4% a year · deepest fall -54.0% · just holding +45.8% a year
pass binance/spot/ETH/1d base: 42 trades · +42.5% a year · deepest fall -67.9% · just holding +32.4% a year
pass upbit/spot/BTC/1d base: 40 trades · +58.5% a year · deepest fall -72.5% · just holding +50.7% a year
pass upbit/spot/ETH/1d base: 38 trades · +73.7% a year · deepest fall -65.9% · just holding +36.9% a year
verdict: fail · fail [better than luck, still alive] · unknown [correlation with operation, the closed last year] · caution [concentration (20 trades)]
```

Your numbers will differ a little: the newest year is left out on purpose (see below), so the period moves on every day.

The period is 2017 to the end of 2025. In words: `sma_trend` earned about as much as holding the coin. `channel` earned more, and how much more depends on the exchange: +42.5% a year with ETH on Binance, +73.7% on Upbit, by the same rule. A gap like that shows how much chance is in such a number. Both fell by more than half on the way. `pullback` earned nothing.

## How to read it

- **a year**: the return of one year on average, compounded, with all of the capital in every trade. A round trip costs 0.20%. The size written in the files (`default_qty_value`) does not matter here; the engine that trades on paper gives each strategy a small share.
- **deepest fall**: how far the capital fell from its highest point on the way. Look at this number first. −64% means that of 100 dollars at the top 36 were left, and that it takes +178% to come back.
- **just holding**: the same coin bought at the start and never sold. A rule that earns less than that and falls as deep has added nothing.
- **pass, fail in front of a line** means little: at least 20 trades and a return above zero, also when every entry comes one bar late.
- **The last line, `verdict`, is the one that counts.** `fail` names the checks that failed, `unknown` what could not be measured (no paper trades to compare with; the last year is not opened for a strategy that failed), `caution` a weak spot.

Good-looking returns and a failed verdict are no contradiction. Both coins rose a great deal in these years, and almost any rule that was often in the market earned something. The verdict asks whether the rule did it: is it better than the luckiest of many useless rules, does it hold without its best year and its best trades, did it still earn in the last year. Expect your own ideas to fail here too. The checks one by one: [`JUDGING.md`](JUDGING.md).

**The last year is closed.** All numbers end one year before today. That year is opened once, by the verdict, when everything else has passed.

These are backtests: past prices, no order book, no real order. They do not say what the rules will earn.

## Watch them trade on paper

```bash
docker compose -f compose.demo.yml up --build
```

`http://127.0.0.1:8000/app/` shows `directional`, `sma_trend`, `pullback` and the five below on BTC and ETH with paper money at real prices. The verdicts of the command above are on the screen **Tests**, check by check. Open one and the trades it counted are there too, on the bars it was tested on: pick a trade and the chart goes to it.

![A verdict on the screen Tests, opened: its trades on the chart](img/tests.png)

A file strategy buys only when its own signal comes. If `sma_trend` has been above its average for weeks, it waits for the next time the price crosses it; `pullback` may wait for months. `directional` follows the same rule as `sma_trend` with an engine of its own, and judges at once at the start. `channel` is a test candidate and does not trade.

So that there is something to watch, five more files trade in the demo that decide every one or two hours. Each buys spot, only when it holds nothing, and sells by its own rule:

| File | Rule | Bars | Buys a year, both coins |
|---|---|---|---|
| [`heikin_run.pine`](../strategies/heikin_run.pine) | Buy three rising averaged candles without a lower wick, sell after two falling ones | 1 hour | about 430 |
| [`band_return.py`](../strategies/band_return.py) | Buy under the lower Bollinger band, sell at the middle line | 2 hours | about 170 |
| [`strong_trend.pine`](../strategies/strong_trend.pine) | Buy when a strong rise begins (ADX, RSI), sell under the average of 20 | 2 hours | about 210 |
| [`line_channel.py`](../strategies/line_channel.py) | Buy far below a straight line through the last 100 closes, sell at the line | 2 hours | about 70 |
| [`pivot_break.pine`](../strategies/pivot_break.pine) | Buy above the last confirmed high, sell below the last confirmed low | 2 hours | about 100 |

Together that is two or three buys a day on average (Binance, 2017 to 2025), some days none and some days many. **They are there to be watched, not to earn:** all five fail the verdict, and four of them lost money on Binance with a cost of 0.20% a round trip. They are simpler relatives of rules in the next section. To judge one yourself:

```bash
rust/target/release/at-lab data --fetch --venues binance,upbit --markets spot --targets BTC,ETH --tfs 1h      # several minutes
rust/target/release/at-lab judge pivot_break --venues binance,upbit --markets spot --targets BTC+ETH --tfs 2h
```

What switches the files on is [`config/demo/samples.yaml`](../config/demo/samples.yaml), nothing else.

## Ten more rules, in Rust

More kinds of rules, to show what a candidate file can say: bands, averaged bars, trend strength, straight lines, pivots, volume, funding, the calendar. **None of them is worth trading.** On BTC and ETH every set that fits coins fails the verdict (January 2, 2027); some earned a little while the coins rose, less than holding them or by luck. Nothing was tuned to change that.

| Name | Rule | Market and bars |
|---|---|---|
| [`mr_bands`](../rust/at-lab/src/candidates/mr_bands.rs) | Buy under a Bollinger, Keltner or Donchian band, sell at its middle | any, 1 day or 2 hours |
| [`heikin`](../rust/at-lab/src/candidates/heikin.rs) | Three Heikin-Ashi bars in a row without a wick, in the direction of the four-hour one | any, 1 hour |
| [`adx_rules`](../rust/at-lab/src/candidates/adx_rules.rs) | Go with a trend when ADX gets strong, or fade a far close while there is none | any, 1 day or 2 hours |
| [`regression_channel`](../rust/at-lab/src/candidates/regression_channel.rs) | Fade the edge of a straight line through the last 100 closes | any, 2 or 4 hours |
| [`dip_to_average`](../rust/at-lab/src/candidates/dip_to_average.rs) | Buy a dip to the average of 60 inside a rise | any, 1 day |
| [`pivot_lines`](../rust/at-lab/src/candidates/pivot_lines.rs) | Breaks of, or bounces from, lines through confirmed highs and lows | any, 2 hours |
| [`volume_divergence`](../rust/at-lab/src/candidates/volume_divergence.rs) | Buy the third new high on less volume | any, 1 day |
| [`funding_jump`](../rust/at-lab/src/candidates/funding_jump.rs) | Go with a funding rate that jumped by half | perpetual futures, 8 hours |
| [`calendar_days`](../rust/at-lab/src/candidates/calendar_days.rs) | Hold on certain days: turn of the month, January, before a holiday, expiries | coins, US or Korean stocks by set, 1 day or 1 hour |
| [`deep_dip`](../rust/at-lab/src/candidates/deep_dip.rs) | Buy a fall of three deviations on heavy volume, sell at the average | any, 1 day |

Run one like `channel`, from the repository folder:

```bash
rust/target/release/at-lab data --fetch --venues binance --markets spot --targets BTC,ETH --tfs 1d
rust/target/release/at-lab mr_bands --venues binance --markets spot --targets BTC,ETH --tfs 1d
rust/target/release/at-lab judge mr_bands --sets 1d_donch --venues binance --markets spot --targets BTC+ETH --tfs 1d
```

They are for testing only and cannot be switched on for paper trading. A set of `calendar_days` that follows a stock market refuses the bars of a coin, and says so.

## Make your own

1. Copy `strategies/sma_trend.pine` or `strategies/pullback.py` to `strategies/private/my_rule.pine` (or `.py`; make the folder first), change `name:` in the first lines and then the rule.
2. Build, look at it, test it:
   ```bash
   (cd rust && cargo build --release --locked -p at-lab)
   rust/target/release/at-lab plugins                 # refused? the line and the reason stand here
   rust/target/release/at-lab my_rule --venues binance,upbit --markets spot --targets BTC,ETH --tfs 1d
   rust/target/release/at-lab judge my_rule --venues binance,upbit --markets spot --targets BTC --tfs 1d
   ```
3. On paper: [`DEVELOPMENT.md`](DEVELOPMENT.md), "From the file to paper".

Do not turn the numbers until the result looks good. Every try is counted and makes the verdict stricter, because the best of many tries looks good by luck.
