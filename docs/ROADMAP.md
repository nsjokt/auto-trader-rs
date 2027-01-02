# Where this came from and where it goes

One person's project, built with an AI coding assistant. This page says what was done, what was learned, what comes next and what will not be done. There are no dates for what comes next.

> Everything so far is paper trading: real prices, simulated orders. **Trading with real money has not been tested.**

![The way here in eight steps, and what is open](img/journey.svg)

## The way here

| When | What |
|---|---|
| May 2026 | First version, in Python: crypto only, six strategies |
| June – July | Rules for testing a strategy before believing it: costs, coins that no longer exist, recent years alone |
| November | One engine for the backtest and for paper trading, so that both make the same decision on the same bar. Orders no longer care whether it is a coin or a stock |
| December 21 – 26 | Everything rewritten in Rust, compared with Python trade by trade, then the Python deleted. Seven years with four engines: 53 s before, 0.23 s after |
| December 22 – 31 | Strategies as files: first Pine Script, then a description in your own words |
| December 29 | This repository opened |
| December 30 | Markets as plug-ins: daily prices of Korean stocks beside those of the US |
| January 1, 2027 | Python strategy files, three samples with their returns, every trade of a test on the chart |
| January 1, 2027 | The judge itself put to the test, and a condition that never came true is named |

## What we learned
- **Most ideas fail.** In December 2026, 120 rules went through the tests in four rounds of 30. None was adopted. They were about trend, short moves, what happens inside one-minute bars, and combinations of the better parts of the rounds before.
- **Profit on average is not enough.** In the first round 28 of the 30 rules made money on average. Almost all of it came from being long in two rising markets.
- **The backtest has to be the program that trades.** While there were two, their results differed, and it took a full review to find out why.
- **A test can look like proof and be luck.** So every try for an idea is counted, each try makes the limit stricter, and the last year of prices is opened only once.
- **Our own judge errs on the side of no.** We let it judge rules whose right answer is known, 1000 tries each on daily prices of Bitcoin and Ether. Useless rules passed in 0 to 0.4% of the tries. A strong trend hidden in the prices was found in only 2 to 11%, depending on the rule. So a pass means something, and a "fail" on two coins is weak evidence against an idea.

That is why so much of this repository is about testing and so little about strategies.

## Next
Nothing is scheduled. The paper trades add up, and each is compared with a replay of the same days.

## Open, not decided
- Testing strategies on stocks with the same checks as crypto
- Paper trading of Korean stocks
- More countries: [one file each](DEVELOPMENT.md), help is welcome

## Not planned
- Real orders in this repository. The program accepts no mode other than paper.
- Borrowed money: leverage stays at 1. The one exception is in the [README](../README.md).
- Selling it, selling signals, or promising returns.
- Publishing the other strategies.
