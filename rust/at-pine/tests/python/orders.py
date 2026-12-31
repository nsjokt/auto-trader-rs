"""
@pyne
Converted from Pine Script by pine2pyne. orders.pine
"""
from pynecore.lib import bar_index, close, input, low, plot, script, strategy

@script.strategy('orders', overlay=True, initial_capital=10000, default_qty_type=strategy.fixed, default_qty_value=2, pyramiding=2, commission_type=strategy.commission.percent, commission_value=0.1, process_orders_on_close=False, use_bar_magnifier=False)
def main(
        n: int = input.int(4, 'n'),
):
    up: bool = (close > close[1])
    if (((bar_index % n) == 0) and (strategy.position_size <= 0)):
        strategy.entry('L', strategy.long)
    if (((bar_index % n) == 1) and (strategy.position_size > 0)):
        strategy.exit('X', 'L', stop=(strategy.position_avg_price - 3), limit=(strategy.position_avg_price + 5))
    if ((bar_index % (n * 5)) == ((n * 4) + 2)):
        strategy.close('L', comment='time')
    if (((bar_index % (n * 5)) == ((n * 4) + 3)) and (not up)):
        strategy.entry('S', strategy.short, qty=1, stop=(low - 1))
    if ((bar_index % (n * 5)) == 0):
        strategy.cancel('S')
    plot(strategy.position_size, 'size')
    plot(strategy.closedtrades, 'closed')
    plot(strategy.netprofit, 'net')
