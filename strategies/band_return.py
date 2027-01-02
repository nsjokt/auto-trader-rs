# name: band_return
# what: buys a close under the lower Bollinger band, sells when the price is back at the middle line
# market: spot
# interval: 2h

from pynecore.lib import *

strategy("Back to the middle of the band", overlay=True, default_qty_type=strategy.percent_of_equity, default_qty_value=10)
length = input.int(20, "Length (bars)", minval=2)
width = input.float(2.0, "Width (standard deviations)", minval=0.1)

middle = ta.sma(close, length)
lower = middle - width * ta.stdev(close, length)

if close < lower and strategy.position_size == 0:
    strategy.entry("Long", strategy.long)
# A market that keeps falling never comes back to the middle in time: out at 12 % below the entry.
strategy.exit("Stop", "Long", stop=strategy.position_avg_price * 0.88)
if close >= middle:
    strategy.close("Long")
