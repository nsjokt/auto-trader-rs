// Reviewer tests from screen review round 4 (2026-12-25) folded in — verdict results/m91_review/ui/qa4/verdict.md.
// Control tests that run the Board chart's last-bar handling (N1·L9) in effect order — all three stay on.
// Runs the real CandleChart source in react effect order (only react's useRef/useEffect and lightweight-charts are fake). update() rejects an earlier time as the real one does.
import { beforeEach, expect, it, vi } from 'vitest';
const H = vi.hoisted(() => ({ on: false, i: 0, slots: [] as any[], pend: [] as (() => void)[], bars: [] as any[], sets: 0 }));
vi.mock('react', async orig => {
  const R = await orig<any>();
  const useRef = (v: any) => (H.on ? (H.slots[H.i] ??= { current: v }, H.slots[H.i++]) : R.useRef(v));
  const useEffect = (f: any, d: any[]) => {
    if (!H.on) return R.useEffect(f, d);
    const k = H.i++, p = H.slots[k];
    if (!p || d.some((x, j) => !Object.is(x, p[j]))) { H.slots[k] = d; H.pend.push(f); }
  };
  return { ...R, default: R, useRef, useEffect };
});
vi.mock('lightweight-charts', () => ({
  CandlestickSeries: {}, LineStyle: {}, TickMarkType: { Time: 3 }, createSeriesMarkers: () => ({ setMarkers() {} }),
  createChart: () => ({ remove() {}, timeScale: () => ({ setVisibleLogicalRange() {} }), addSeries: () => ({
    applyOptions() {}, removePriceLine() {}, createPriceLine: () => ({}),
    setData: (b: any[]) => { H.sets++; H.bars = b.map(x => ({ ...x })); },
    update: (b: any) => { const l = H.bars[H.bars.length - 1]; if (l && b.time < l.time) throw new Error('Cannot update oldest data'); if (l && l.time === b.time) H.bars[H.bars.length - 1] = b; else H.bars.push(b); },
  }) }),
}));
import { CandleChart } from '../components/EngineChart';
const NO: any[] = [];
const draw = (id: string, candles: any[], live: number | null | undefined, now: number, tfSec: number | undefined = 60) => {
  vi.setSystemTime(now * 1000); H.on = true; H.i = 0;
  CandleChart({ id, symbol: id.split('|')[0], candles, trades: NO, positions: NO, selected: null, live, tfSec });
  H.on = false; H.pend.splice(0).forEach(f => f());
  const b = H.bars[H.bars.length - 1]; return b && [b.time, b.open, b.high, b.low, b.close];
};
const bar = (t: number, o: number, h: number, l: number, c: number) => ({ t, o, h, l, c, v: 1 });
beforeEach(() => { vi.useFakeTimers(); Object.assign(H, { i: 0, slots: [], pend: [], bars: [], sets: 0 }); });

it('bar rolls over → quotes drop and return → server bar arrives → clock goes back', () => {
  const a = [bar(0, 10, 11, 9, 10)];
  expect(draw('SOL|1m', a, 10.5, 30)).toEqual([0, 10, 11, 9, 10.5]);
  expect(draw('SOL|1m', a, 10, 61)).toEqual([60, 10, 10, 10, 10]);
  expect(draw('SOL|1m', a, 12, 62)).toEqual([60, 10, 12, 10, 12]);
  expect(draw('SOL|1m', a, 11, 59)).toEqual([60, 10, 12, 10, 11]);           // even if the clock goes back it does not update with an earlier bar
  expect(draw('SOL|1m', a, null, 63)).toEqual([0, 10, 11, 9, 10]);            // N1: back to the received bars
  expect(draw('SOL|1m', a, 11, 64)).toEqual([60, 10, 12, 10, 11]);            // carries on when quotes return
  const b = [...a, bar(60, 10.2, 12.5, 9.8, 11)];
  expect(draw('SOL|1m', b, 11.1, 65)).toEqual([60, 10.2, 12.5, 9.8, 11.1]);
  expect(draw('SOL|1m', b, 11, 121)).toEqual([120, 11, 11, 11, 11]);
  expect(draw('SOL|1m', [...b], 13, 122)).toEqual([120, 11, 13, 11, 13]);     // late server bars (still only up to 60)
  expect(draw('SOL|1m', [...b, bar(120, 11, 11.5, 10.9, 11.2)], 11.3, 125)).toEqual([120, 11, 11.5, 10.9, 11.3]);
});
it('symbol·interval switch: placeholder (live=null) → new bars → quote', () => {
  const a = [bar(0, 10, 11, 9, 10)], e = [bar(0, 100, 101, 99, 100)];
  draw('SOL|1m', a, 10, 61); draw('SOL|1m', a, null, 62);
  expect(draw('ETH|1m', e, null, 63)).toEqual([0, 100, 101, 99, 100]);
  expect(draw('ETH|1m', e, 100.5, 64)).toEqual([60, 100.5, 100.5, 100.5, 100.5]);
  expect(draw('SOL|1m', a, 10.4, 66)).toEqual([60, 10.4, 10.4, 10.4, 10.4]);  // a switch with live right away (both are remembered values)
  expect(draw('SOL|5m', a, 10.6, 67, 300)).toEqual([0, 10, 11, 9, 10.6]);
});
it('Engine screen (no live): the same bars are not laid down again', () => {
  const a = [bar(0, 10, 11, 9, 10)];
  draw('e|SOL', a, undefined, 1, undefined); draw('e|SOL', a, undefined, 100, undefined);
  expect(H.sets).toBe(1); expect(H.bars.length).toBe(1);
});
