import type { Trade } from '../api';
import { barTime, toSec } from './time';

// Trade selection uses a stable key, not the row number — the same trade stays selected when a 10-second refresh inserts a new one in front.
export const tradeKey = (t: Trade) => `${t.opened_at}|${t.closed_at}|${t.symbol}`;
export const findTrade = (trades: Trade[], key: string | null): Trade | null =>
  key == null ? null : trades.find(t => tradeKey(t) === key) ?? null;

/** Detail-area branch — with earlier data, one failed refresh does not tear down the chart. */
export function detailView(error: unknown, data: unknown, notFound: boolean): 'notfound' | 'data' | 'error' | 'loading' {
  if (notFound) return 'notfound';
  if (data) return 'data';
  return error ? 'error' : 'loading';
}

/** Entry to exit ±20 bars (logical index). A trade earlier than the loaded bars → null — no scrolling. */
export function tradeRange(t: Trade, bars: number[]): { from: number; to: number } | null {
  if (!bars.length) return null;
  const s = toSec(t.opened_at), e = toSec(t.closed_at);
  if (s < bars[0]) return null;
  return { from: bars.indexOf(barTime(s, bars)) - 20, to: bars.indexOf(barTime(e, bars)) + 20 };
}
