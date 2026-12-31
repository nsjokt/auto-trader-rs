# name: pullback
# what: buys a short dip while the longer trend is up; sells at the average, at a 5 % stop or after 30 bars
# market: spot
# interval: 4h

# The sample in Python. Nothing here is run by Python: the build translates it, and tests and paper trading run the same code.
# ta.*, close and strategy.* are Pine's; x[1] is the value one bar ago. The numbers are the usual textbook ones, not tuned.
from pynecore.lib import *
from pynecore.types import Persistent

# A tenth of the capital in each trade. Without this line TradingView's rule holds, all of it: when the next bar opens a little higher the order cannot be paid for and is left out.
strategy("Pullback", default_qty_type=strategy.percent_of_equity, default_qty_value=10)
length = input.int(14, "RSI length (bars)", minval=2)


def bars_held():
    """Bars since the entry; Persistent keeps its value from bar to bar."""
    n: Persistent[int] = 0
    if strategy.position_size > 0:
        n += 1
    else:
        n = 0
    return n


rsi = ta.rsi(close, length)
rising = close > ta.sma(close, 200)
dip = rsi < 30 and rsi[1] >= 30
held = bars_held()

if rising and dip:
    strategy.entry("Long", strategy.long)
strategy.exit("Stop", "Long", stop=strategy.position_avg_price * 0.95)
if held >= 30 or close > ta.sma(close, 20):
    strategy.close("Long")
