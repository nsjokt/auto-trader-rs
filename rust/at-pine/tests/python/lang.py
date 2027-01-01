# What Python does and Pine does not: one plot for each. The values by hand are in tests/convert.rs.
from pynecore.types import Persistent
from pynecore.lib import *

indicator("lang")


def grade(x):
    """A return in the middle ends the function."""
    if x > 13:
        return 3
    if x > 10:
        if x > 100:
            return 9
    else:
        return 1
    return 2


def count(step: float) -> float:
    total: Persistent[float] = 0
    total += step
    return total


def held(x):
    best = x
    for k in range(3):
        if k == 1:
            continue
        best = max(best, k * 5)
    return best


# set for the first time inside a block, used after it
if close > open:
    side = 1
    size, extra = 2, 3
elif close > 10:
    side = -1
    size, extra = 4, 5
else:
    side = -2
    size, extra = 6, 7

down = 0
for k in range(5, 0, -2):
    down = down * 10 + k
rounds = 0
for k in range(2, bar_index):
    rounds += 1
last = 7
for last in range(bar_index):
    pass
steps = 0
for i in range(4):
    steps += i
    i = 100

ups: Persistent[int] = 0
if side == 1:
    ups += 1
a = count(1)
b = count(10)
low_, high_ = 1, close
low_, high_ = high_, low_
n = 0
while True:
    n += 1
    if n * n > close: break
seen: Persistent[list[float]] = array.new_float()
seen.push(close)

# a loop that changes the list it walks sees the change
chain = array.from_items(1.0, 2.0, 3.0, 4.0)
for k, v in enumerate(chain):
    if k + 1 < len(chain):
        chain.set(k + 1, chain.get(k + 1) + v)
grown = array.from_items(1.0)
turns = 0
for v in grown:
    turns += 1
    if turns == 2:
        continue
    if len(grown) < 6:
        grown.push(9.0)
left = array.from_items(1.0, 2.0, 3.0, 4.0)
taken = 0.0
for v in left:
    taken += v
    array.remove(left, 0)
# a value of every bar, read on some bars only
flow = 0.0
if close > open:
    flow = ta.obv

plot(grade(close), "grade")
plot(side, "side")
plot(size * 10 + extra, "pair")
plot(down, "down")
plot(rounds, "rounds")
plot(last, "last")
plot(steps, "steps")
plot(ups, "ups")
plot(b - a, "calls")
plot(close[1], "past")
plot(1 if not close == 9 else 0, "not")
plot(low_ - high_, "swap")
plot(n, "n")
plot(len(seen), "len")
plot(held(close), "held")
plot(7 / 2 + 7 % 4, "div")
plot(chain.get(3), "chain")
plot(turns, "turns")
plot(taken, "taken")
plot(flow, "flow")
