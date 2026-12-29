import { describe, expect, it } from 'vitest';
import { tfMs, tickBar, normTrade, srView, alertDir, roundAlert, cmpSeries, dropLines, barSpan, onBars } from './extras';

describe('tick mode', () => {
  it('TF string → ms', () => { expect(tfMs('15m')).toBe(900_000); expect(tfMs('1d')).toBe(86_400_000); expect(tfMs('x')).toBe(0); });
  it('same bar: high, low, close and volume updated; next bar: a new one', () => {
    const tf = 3_600_000;
    let b = tickBar(null, { p: 10, q: 1, T: 3_600_000 * 5 + 10 }, tf);
    b = tickBar(b, { p: 12, q: 2, T: 3_600_000 * 5 + 20 }, tf);
    b = tickBar(b, { p: 9, q: 1, T: 3_600_000 * 5 + 30 }, tf);
    expect(b).toEqual({ t: 18000, o: 10, h: 12, l: 9, c: 9, v: 4 });
    expect(tickBar(b, { p: 11, q: 1, T: 3_600_000 * 6 }, tf)).toEqual({ t: 21600, o: 11, h: 11, l: 11, c: 11, v: 1 });
  });
});

describe('strategy overlay', () => {
  const tr = [
    normTrade('2026-01-01T00:00:00', '2026-01-02T00:00:00', 'Direction.LONG', 5),
    normTrade('2026-01-03T00:00:00', '2026-01-04T00:00:00', 'short', -2),
    normTrade('2026-01-05T00:00:00', '2026-01-06T00:00:00', 'directional', 1),
  ];
  it('reading the side (Direction.LONG, short, unknown)', () => expect(tr.map(t => t.long)).toEqual([true, false, null]));
  it('only up to the cursor is revealed — stats cover everything up to the cursor, markers only inside the window', () => {
    const cur = Date.UTC(2026, 0, 4) / 1000;
    const v = srView(tr, [{ ts: Date.UTC(2026, 0, 2) / 1000, equity: 1005 }, { ts: Date.UTC(2026, 0, 6) / 1000, equity: 1004 }], cur,
      { f: Date.UTC(2026, 0, 3) / 1000, t: Infinity });
    expect([v.n, v.wins, v.cum]).toEqual([2, 1, 3]);
    expect(v.markers.map(m => m.text)).toEqual(['S', '−2']);   // the first trade is outside the window
    expect(v.equity).toEqual([]);                               // no capital points inside the window up to the cursor
    expect(v.bal).toBe(1005);
    expect(v.rows.map(r => r.pnl)).toEqual([-2, 5]);            // latest first
  });
});

describe('price alerts and comparison line', () => {
  it('above the current price = upward break alert', () => { expect(alertDir(105, 100)).toBe('above'); expect(alertDir(95, 100)).toBe('below'); expect(alertDir(95, null)).toBe('below'); });
  it('price rounding digits (as in /tv)', () => { expect(roundAlert(1234.5678)).toBe(1234.57); expect(roundAlert(1.234567)).toBe(1.2346); expect(roundAlert(0.0123456)).toBe(0.012346); });
  it('comparison line = % with the first close as 100', () => {
    expect(cmpSeries([{ t: '2026-01-01T00:00:00', c: 50 }, { t: '2026-01-02T00:00:00', c: 75 }]).map(x => x.value)).toEqual([100, 150]);
    expect(cmpSeries([{ t: '2026-01-01T00:00:00', c: 0 }])).toEqual([]);
  });
});

describe('price line cleanup', () => {
  it('a line is removed from the series that made it (also after candle↔line switches) — review front #3·#7', () => {
    const removed: string[] = [];
    const ser = (n: string) => ({ removePriceLine: (l: string) => removed.push(n + ':' + l) });
    const arr: [any, any][] = [[ser('candle'), 'entry'], [ser('line'), 'exit']];
    dropLines(arr);
    expect(removed).toEqual(['candle:entry', 'line:exit']);
    expect(arr).toEqual([]);
  });
});

describe('overlay points snapped to bars on the chart (12-25 batch 2 review W-1·W-2·X-6)', () => {
  const H = 3600, bars = [0, 1, 2, 3].map(i => i * H);      // four 1-hour bars: 0·1·2·3 o'clock
  it('bar length = the shortest of the near gaps — not the long gap of a weekend or missing bars, and for grouped bars a group is one bar', () => {
    expect(barSpan(bars)).toBe(H); expect(barSpan([0, 86400, 4 * 86400])).toBe(86400); expect(barSpan([0, 3 * 86400, 4 * 86400])).toBe(86400);
    expect(barSpan([0, 18 * H, 36 * H])).toBe(18 * H); expect(barSpan([5])).toBe(Infinity); expect(barSpan([])).toBe(Infinity);
  });
  it('a time inside a bar goes to the start of that bar — other values unchanged', () => {
    expect(onBars([{ time: 10, k: 'a' }, { time: H + 700, k: 'b' }, { time: 3 * H + 3599, k: 'c' }], bars))
      .toEqual({ pts: [{ time: 0, k: 'a' }, { time: H, k: 'b' }, { time: 3 * H, k: 'c' }], dropped: 0 });
  });
  it('points before the first bar or after the last bar ends are dropped and counted — not glued to an unrelated end bar', () => {
    expect(onBars([{ time: -1 }, { time: 3 * H + 3599 }, { time: 4 * H }, { time: 9 * H }], bars)).toEqual({ pts: [{ time: 3 * H }], dropped: 3 });
  });
  it('a line (lastOnly) gets one last value per bar (the chart refuses two points at one time) · marks can be several per bar', () => {
    expect(onBars([{ time: 10, value: 1 }, { time: 20, value: 2 }, { time: H, value: 3 }], bars, true).pts).toEqual([{ time: 0, value: 2 }, { time: H, value: 3 }]);
    expect(onBars([{ time: 10, value: 1 }, { time: 20, value: 2 }], bars).pts).toEqual([{ time: 0, value: 1 }, { time: 0, value: 2 }]);
  });
  it('no bars: everything is dropped · a single bar: its length is unknown, so later points go on that bar', () => {
    expect(onBars([{ time: 5 }], [])).toEqual({ pts: [], dropped: 1 });
    expect(onBars([{ time: -5 }, { time: 5 }, { time: 9e9 }], [0])).toEqual({ pts: [{ time: 0 }, { time: 0 }], dropped: 1 });
  });
  it('the points received are not changed', () => { const pts = [{ time: 10 }]; onBars(pts, bars); expect(pts).toEqual([{ time: 10 }]); });
});
