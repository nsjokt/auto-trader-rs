import { describe, expect, it } from 'vitest';
import type { Position, Trade } from '../api';
import { buildMarkers, buildPriceLines, buildTradeLines, liveBar } from './chartModel';

const pos = (o: Partial<Position>): Position => ({
  position_id: 'p', symbol: 'SOL', side: 'short', size_usd: 200, opened_at: '2026-12-04T22:00:17Z',
  entry_price: 100, sl_price: 105, tp_price: 90, last_price: 110, unrealized_pct: -10, unrealized_usd: -20, ...o,
});
const trade = (o: Partial<Trade>): Trade => ({
  opened_at: '1970-01-01T02:10:00Z', closed_at: '1970-01-01T03:50:00Z', symbol: 'SOL', side: 'long',
  size_usd: 100, pnl_usd: 12.4, entry_price: 10, exit_price: 11, reason: 'tp', pnl_pct: 12.4, ...o,
});
const BARS = [0, 7200, 14400, 21600];

describe('buildPriceLines', () => {
  it('short at a loss → red entry line, loss −10.00% in the title', () => {
    const lines = buildPriceLines([pos({})]);
    const entry = lines.find(l => l.title.includes('entry'))!;
    expect(entry.color).toBe('#ef5350');
    expect(entry.title).toContain('loss −10.00%');
    expect(entry.title).toContain('short entry');
    expect(lines.map(l => l.title)).toEqual(expect.arrayContaining(['Stop', 'Target']));
  });
  it('P&L unknown → side colour (long green), no number', () => {
    const [entry] = buildPriceLines([pos({ side: 'long', unrealized_pct: null, sl_price: null, tp_price: null })]);
    expect(entry.color).toBe('#26a69a');
    expect(entry.title).toBe('long entry');
  });
  it('no entry price → no line', () => {
    expect(buildPriceLines([pos({ entry_price: null, sl_price: null, tp_price: null })])).toEqual([]);
  });
});

describe('buildMarkers', () => {
  it('0 trades and positions → []', () => {
    expect(buildMarkers([], [], BARS)).toEqual([]);
  });
  it('entry and exit in the same bar → 2 markers with the same time', () => {
    const m = buildMarkers([trade({})], [], BARS);
    expect(m).toHaveLength(2);
    expect(m[0].time).toBe(7200);
    expect(m[1].time).toBe(7200);
    expect(m.find(x => x.shape === 'arrowUp')!.position).toBe('belowBar');
    expect(m.find(x => x.shape === 'circle')!.text).toBe('+12');
  });
  it('order record (stock rebalancing: no P&L, no exit price) = one arrow — no exit dot drawn', () => {
    const order = trade({ opened_at: '1970-01-01T02:10:00Z', closed_at: '1970-01-01T02:10:00Z', pnl_usd: null, pnl_pct: null, exit_price: null, reason: 'rebalance' });
    const m = buildMarkers([order], [], BARS);
    expect(m.map(x => [x.shape, x.text])).toEqual([['arrowUp', 'buy']]);      // an order line is 'buy', not 'long' (12-24 review A5)
    const sold = trade({ ...order, side: 'short' });
    expect(buildMarkers([sold], [], BARS).map(x => [x.shape, x.text])).toEqual([['arrowDown', 'sell']]);      // writing 'short' reads the day it was sold as an open short
    expect(buildTradeLines(sold).map(l => l.title)).toEqual(['sell']);
    expect(buildTradeLines(trade({ side: 'short' })).map(l => l.title)).toEqual(['short entry', 'Exit']);      // a trade with P&L stays as it is
    // when the holding made by that order comes too, one mark ('holding')
    const held = pos({ symbol: 'SOL', side: 'long', opened_at: '1970-01-01T02:10:00Z' });
    expect(buildMarkers([order], [held], BARS).map(x => x.text)).toEqual(['long holding']);
    // a trade with P&L stays as it is (entry + exit)
    expect(buildMarkers([trade({})], [held], BARS)).toHaveLength(3);
  });
  it('holding entry marker', () => {
    const m = buildMarkers([], [pos({ opened_at: '1970-01-01T06:30:00Z' })], BARS);
    expect(m).toHaveLength(1);
    expect(m[0].text).toBe('short holding');
    expect(m[0].shape).toBe('arrowDown');
    expect(m[0].time).toBe(21600);
  });
  it('trades earlier than the loaded bars are not piled on the first bar', () => {
    expect(buildMarkers([trade({ opened_at: '1969-12-31T00:00:00Z', closed_at: '1969-12-31T01:00:00Z' })], [], BARS)).toEqual([]);
  });
  it('sorted by time', () => {
    const m = buildMarkers([trade({ opened_at: '1970-01-01T04:00:00Z', closed_at: '1970-01-01T06:00:00Z' }), trade({})], [], BARS);
    expect(m.map(x => x.time)).toEqual([...m.map(x => x.time)].sort((a, b) => a - b));
  });
});

describe('fixing the last bar with the price now', () => {
  const last = { t: 7200, o: 10, h: 12, l: 9, c: 11 };
  it('inside the same bar: only the close changes, high and low only when they widen', () => {
    expect(liveBar(last, 11.5, 7200 + 60, 7200)).toEqual({ t: 7200, o: 10, h: 12, l: 9, c: 11.5 });
    expect(liveBar(last, 13, 14399, 7200)).toEqual({ t: 7200, o: 10, h: 13, l: 9, c: 13 });
    expect(liveBar(last, 8, 7300, 7200).l).toBe(8);
  });
  it('once the bar time has passed, a new bar at a multiple of the timeframe', () => {
    expect(liveBar(last, 11.2, 14400, 7200)).toEqual({ t: 14400, o: 11.2, h: 11.2, l: 11.2, c: 11.2 });
    expect(liveBar(last, 11.2, 30000, 7200).t).toBe(28800);      // at the slot of the current bar even when bars were missing for long
  });
});
describe('trade mark text', () => {
  it('side only — no time (the engine screen too: the text of nearby trades covered each other, 12-24)', () => {
    const bars = [0, 7200, 14400];
    const m = buildMarkers([trade({})], [pos({ opened_at: '1970-01-01T02:30:00Z' })], bars);
    expect(m.map(x => x.text)).toEqual(['long', '+12', 'short holding']);
  });
});
describe('buildTradeLines', () => {
  it('two lines: entry and exit', () => {
    expect(buildTradeLines(trade({})).map(l => l.price)).toEqual([10, 11]);
  });
});

import { pricePrecision } from './chartModel';
describe('pricePrecision', () => {
  it('decimal digits fitting the price size', () => {
    expect(pricePrecision(60.7)).toBe(2);
    expect(pricePrecision(0.1217)).toBe(4);
    expect(pricePrecision(0.00685)).toBe(6);
    expect(pricePrecision(undefined)).toBe(2);
  });
});

import { initialRange } from './chartModel';
describe('initially visible range', () => {
  const bars = Array.from({ length: 300 }, (_, i) => i * 3600);
  it('default = latest 120 bars', () => {
    expect(initialRange(bars, [])).toEqual({ from: 180, to: 302 });
  });
  it('a holding entry earlier than that: up to that entry −10 bars', () => {
    const p = pos({ opened_at: new Date(100 * 3600 * 1000).toISOString() });
    expect(initialRange(bars, [p])).toEqual({ from: 90, to: 302 });
  });
  it('no bars → null', () => expect(initialRange([], [])).toBeNull());
});
