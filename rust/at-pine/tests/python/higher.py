"""
@pyne
Converted from Pine Script by pine2pyne. higher.pine
"""
from pynecore.types import Series
from pynecore.lib import barmerge, close, high, math, plot, request, script, syminfo

def rise(src: Series[float]):
    return (1 if (src > src[1]) else 0)

def htf(tf, src: Series[float]):
    return request.security(syminfo.tickerid, tf, src, lookahead=barmerge.lookahead_off)

@script.indicator('higher')
def main():
    c2 = request.security(syminfo.tickerid, '120', close)
    h2, r2 = request.security(syminfo.tickerid, '120', [high, rise(close)])
    gap = request.security(syminfo.tickerid, '120', close, barmerge.gaps_on)
    sum2 = htf('120', math.sum(close, 2))
    sum1 = htf('60', math.sum(close, 2))
    base: float = (close * 2)
    b2 = request.security(syminfo.tickerid, '120', base)
    plot(c2, 'c2')
    plot(h2, 'h2')
    plot(r2, 'r2')
    plot(gap, 'gap')
    plot(sum2, 'sum2')
    plot(sum1, 'sum1')
    plot(b2, 'b2')
    plot(close, 'now')
