# How a strategy is judged

Almost every trading rule looks good on old prices if you try enough of them. So the test here is built the other way round: it does not look for reasons to like a rule, it looks for reasons to throw it out. This page says what it asks, how to read the answer, and how to change the questions.

![How a rule is judged: five groups of questions, the closed year, then one of four answers](img/judging.svg)

## 1. Run it

```bash
rust/target/release/at-lab judge sma_trend --venues binance,upbit --markets spot --targets BTC+ETH --tfs 1d
```

`--venues` are the exchanges; the first is the one it would trade on, the others are there to compare. `--targets` are the coins (`+` puts several into one test). `--tfs` is the length of a bar. The prices have to be there first (`at-lab data --fetch`, see [`GUIDE.md`](GUIDE.md)).

The last line is the answer. The same answer, check by check and with every trade on a chart, is on the screen **Tests**.

## 2. The four answers

| Answer | What it means | What you do |
|---|---|---|
| `fail` | At least one deciding check said no | Let the idea go, or think of a different one. Do not turn its numbers until it passes |
| `unknown` | Nothing said no, but something could not be measured | Get what is missing. **Unknown is never a pass** |
| `caution` | Everything passed but one: without its 20 best trades nothing is left | Look at the trades yourself |
| `pass` | Nobody could refute it | Decide whether it may trade on paper. A pass does not say that it makes money |

In a fresh download no rule can pass: with no settlement of running strategies there is nothing to compare with, so "correlation with operation" stays unknown. `fail` is always meant seriously.

## 3. What is asked

*Decides*: **always** = in every set of checks. **yes** = in the set in use, with its limit if it has one. **reading** = measured and shown, but it decides nothing. The set in use is `standard` in [`config/judge.yaml`](../config/judge.yaml).

**Is the test itself honest?**

| Check | In plain words | Passes when | Decides |
|---|---|---|---|
| `sample` | Are there enough trades to say anything? | 20 trades and 260 bars or more | always |
| `repeatable` | Does the same test give the same result twice? | no difference | always |
| `look-ahead` | Does the rule use prices it could not have known yet? Every signal is worked out again without the bars after it | the same on every bar | always |
| `fill assumptions` | Is the stop sold at a price nobody would get? | a stop slips, and a bar that opens beyond it fills at the open | always |
| `no ruin` | Did it lose everything on the way? | no coin's purse reaches zero | always |

**Does it survive real life?**

| Check | In plain words | Passes when | Decides |
|---|---|---|---|
| `slippage (0.4% round trip)` | You never get the price on the chart. What if it is worse than usual? | still a profit | yes |
| `slippage (0.3% per side)` | And much worse? | still a profit | yes |
| `entering one bar late` | What if you are slow? | still a profit | yes |
| `survivorship` | Coins that died are missing from the data. An average loss is added for one trade in twenty | still a profit | yes |

**Does it still work, and elsewhere too?**

| Check | In plain words | Passes when | Decides |
|---|---|---|---|
| `last two years (from the last exit)` | Did it earn in its last two years of trading? | a profit | yes |
| `last two years (from the end of the data)` | The same, counted from today's end of the prices: a rule that fell asleep does not count as recent | a profit | yes |
| `still alive` | Did the last year still earn something, beyond what just holding the coins gave? | 80% sure | yes, 0.80 |
| `exchange consistency` | Does the same rule earn on other exchanges in the same days? | it earns on the first, and on more than half of the others | yes |

**Was it luck?**

| Check | In plain words | Passes when | Decides |
|---|---|---|---|
| `concentration (10%, at most 10 trades)` | Take the best tenth of its trades away. Is anything left? | still a profit | yes |
| `concentration (20 trades)` | Take the best 20 away | still a profit; missing only this one is a `caution` | yes |
| `T2 yearly return without that year` | Take its best year away | still more than 3% a year | yes |
| `T6 calendar years` | Was it tested over enough years? | 4 or more | yes |
| `better than luck` | Try a hundred useless rules and the best one looks clever. Is this one better than the luckiest of as many tries as you made? | 99% sure | yes, 0.99 |
| `placebo` | The same trades, placed at random times | better than nearly all of them | reading |
| `regime (years)` | How many years were winners? | 7 in 10 | reading |
| `T1 share of the best year` | How much came from one year? | half at most | reading |
| `T3 losing years` | How many years lost? | one in three at most | reading |
| `T4 worst month` | How bad was the worst month? | less than 15% lost | reading |
| `T5 losing months in a row` | How long was the longest losing run? | 6 months at most | reading |

**Does it add anything?**

| Check | In plain words | Passes when | Decides |
|---|---|---|---|
| `correlation with operation` | Does it win and lose on the same days as a strategy that already runs? Then it only makes the same bet bigger | less than 0.5 alike (`auto_promote` in `config.yaml`) | yes |

**The last question**

| Check | In plain words | Passes when | Decides |
|---|---|---|---|
| `the closed last year` | Every test above stops one year before today. Does the rule also earn in the year nobody has looked at? | a profit, and 70% sure that it is no accident | always, 0.70 |

That year is opened once for an idea, and only when nothing else failed or stayed unknown. The result is written down and counts from then on. `dip`, `dip2` and `dip_v2` are the same idea.

A strategy from a file (`strategies/`) gets one more question, "same as the paper engine": the program that would trade it is run over the same history and must hold the same things at the same times.

**Every try counts.** Each set of numbers, each coin and each bar length you ever measured for an idea raises what it must show to be better than luck. The book of tries is `results/lab/trials.jsonl`; do not delete it.

## 4. An example

```
verdict: fail · fail [better than luck, still alive] · unknown [correlation with operation, the closed last year] · caution [concentration (20 trades)]
```

This is the sample `channel`. It earned more than just holding the coin, and it still fails: after taking out what the rising market gave, it is not sure enough that the rule did anything, and least of all in its last year. The closed year was not opened. More of this: [`EXAMPLES.md`](EXAMPLES.md).

## 5. Choose which checks decide

One file, [`config/judge.yaml`](../config/judge.yaml). No build is needed.

```yaml
use: mine                       # the set that decides

sets:
  mine:
    entering one bar late: true
    T4 worst month: true        # put in
    placebo: false              # taken out; without a line it is out too
    better than luck: 0.95      # a number is the limit, for checks that take one
```

`at-lab checks` lists every check and every set. `at-lab judge … --checks mine` shows what another set would say; only the one under `use:` opens the closed year. A misspelt name is an error, not a check that quietly stops deciding. The checks marked *always* need no line and cannot be turned off.

**Choose before you measure.** A set picked because something passes it proves nothing.

## 6. Add a new kind of check

Say you want to refuse every rule that once lost more than 30% from its highest point.

1. One entry in the list `CHECKS` in [`rust/at-lab/src/checks.rs`](../rust/at-lab/src/checks.rs):
   ```rust
   with(free("deepest fall", "me", |x, need| {
       let fall = -stats(&x.all).mdd_mtm;
       (format!("-{fall:.1}%"), format!("< {}%", typed(need)), Some(fall < 100.0 * need))
   }), 0.30, 0.05, 0.90),      // the usual limit, the lowest and the highest the file may set
   ```
   A check gives back three things: what was measured, what is needed, and yes or no. `None` instead of yes or no means "could not be told". `x` holds what was worked out already: the trades, the capital over time, the same rule at higher costs and one bar late.
2. Its words for the screen in `ASKED` in [`webapp/src/components/Verdicts.tsx`](../webapp/src/components/Verdicts.tsx), their Korean in `webapp/src/i18n/locales/ko.ts`, and a row in section 3 of this page. A test fails while one of them is missing.
3. A line in `config/judge.yaml`, for instance `deepest fall: 0.30`. Without it the check is only shown. A test (`rust/at-lab/tests/checks.rs`) holds the set that was decided, so a change to `standard` is made in both places, on purpose.
4. Build, then ask how good the new set is: `at-lab calibrate`.

A check about something the test does not read yet, such as news or the order book, also needs the part that reads it.

## 7. How often is the verdict wrong?

`at-lab calibrate` lets it judge rules that roll dice (every pass is a mistake) and prices with a trend of known size planted in them (every miss is one). On three pairs of coins, daily bars, 1000 tries each:

- Useless rules pass in 0 to 0.4% of the tries.
- A strong real trend is found in only 11 to 66%, depending on the rule and the coins. On a single coin in less than 7%.
- A trend that is over already passes in up to 8%.

So a `pass` is rare and worth something, and a `fail` on few coins is weak evidence: the rule may be good and the test could not see it.

## 8. To read beside the verdict

These stand under it and decide nothing.

- **The best parameter set is luck**: how often the best setting of one half of the time is among the worse ones in the other. 50% is a coin toss.
- **The past typed in**: the rule is asked again with all prices times four, and with all dates a year and a half later. A rule that says "not in 2022" or "buy below 16,500" does not look into the future, and still knows the past. A rule about months or round prices differs honestly.
- **Days instead of trades**: thirty coins bought on five days are five events. The result without the best two days stands next to it.
- **Take-profit traded through**: what is left when touching the price is not enough to be filled.
- **Conditions that were never true** (strategy files): look there first when there are few trades or none.

## 9. What it cannot tell

- Whether the rule will earn from now on. It only says that the past does not refute it.
- What a real order would have got. There is no order book in the past prices, and no real order has ever been sent by this program.
- Whether you picked the idea because you already knew how these years went. Nobody can measure that but you.
