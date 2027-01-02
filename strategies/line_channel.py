# name: line_channel
# what: draws a straight line through the last 100 closes, buys far below it and sells when the price is back at the line
# market: spot
# interval: 2h

from pynecore.lib import *

strategy("Channel around a straight line", overlay=True, default_qty_type=strategy.percent_of_equity, default_qty_value=10)
length = input.int(100, "Closes the line goes through", minval=10)

line = ta.linreg(close, length, 0)
fit = ta.correlation(close, bar_index, length)
# How far the closes lie from the line: what is left of their spread once the line is taken out.
spread = ta.stdev(close, length) * math.sqrt(max(1 - fit * fit, 0))

# Only where the line explains at least 30 % of the closes; the channel is two spreads wide on each side, and its lowest tenth begins at 1.6.
if fit * fit >= 0.3 and close < line - 1.6 * spread and strategy.position_size == 0:
    strategy.entry("Long", strategy.long)
if close >= line:
    strategy.close("Long")
