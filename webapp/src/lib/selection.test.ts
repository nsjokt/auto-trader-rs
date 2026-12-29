import { describe, expect, it } from 'vitest';
import type { Trade } from '../api';
import { detailView, findTrade, tradeKey, tradeRange } from './selection';

const t = (o: string, c: string, s = 'SOL'): Trade => ({
  opened_at: o, closed_at: c, symbol: s, side: 'long', size_usd: 1, pnl_usd: 1,
  entry_price: 1, exit_price: 1, reason: null, pnl_pct: 1,
});

describe('picked trade = stable key (review I1)', () => {
  it('finds the same trade when a new trade is inserted before it', () => {
    const a = t('1970-01-01T01:00:00Z', '1970-01-01T02:00:00Z');
    const b = t('1970-01-01T03:00:00Z', '1970-01-01T04:00:00Z');
    const key = tradeKey(a);
    expect(findTrade([b, a], key)).toBe(a);
    const c = t('1970-01-01T05:00:00Z', '1970-01-01T06:00:00Z');
    expect(findTrade([c, b, a], key)).toBe(a);
  });
  it('missing key or null → null', () => {
    expect(findTrade([], 'x')).toBeNull();
    expect(findTrade([t('a', 'b')], null)).toBeNull();
  });
});

describe('previous data kept when a refresh fails (review I3)', () => {
  it('with data, data even on an error', () => {
    expect(detailView(new Error('502'), { x: 1 }, false)).toBe('data');
  });
  it('NotFound first', () => {
    expect(detailView(new Error('nf'), { x: 1 }, true)).toBe('notfound');
  });
  it('no data + error → error, neither → loading', () => {
    expect(detailView(new Error('x'), undefined, false)).toBe('error');
    expect(detailView(null, undefined, false)).toBe('loading');
  });
});

describe('trade → chart range (review M1)', () => {
  const bars = [0, 7200, 14400, 21600, 28800];
  it('entry to exit ±20 bars', () => {
    expect(tradeRange(t('1970-01-01T02:10:00Z', '1970-01-01T04:10:00Z'), bars)).toEqual({ from: -19, to: 22 });
  });
  it('a trade earlier than the loaded bars → null (does not jump to the left edge)', () => {
    expect(tradeRange(t('1969-12-31T00:00:00Z', '1970-01-01T02:00:00Z'), bars)).toBeNull();
    expect(tradeRange(t('1970-01-01T01:00:00Z', '1970-01-01T02:00:00Z'), [])).toBeNull();
  });
});
