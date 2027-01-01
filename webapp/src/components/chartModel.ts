// Lines and markers placed on the chart — pure functions (under test). Times are snapped to bars with barTime.
import type { Position, Trade } from '../api';
import { pnlClass, pnlText, signed } from '../lib/format';
import { barTime, toSec } from '../lib/time';
import { t as tr } from '../i18n';

export const UP = '#26a69a';
export const DOWN = '#ef5350';
const MUTED = '#787b86';
/** Background and bar style for small charts that are not moved by hand (LLM decision screen). */
export const BASE = {
  autoSize: true, layout: { background: { color: '#131722' }, textColor: '#d1d4dc', fontSize: 10 },
  grid: { vertLines: { visible: false }, horzLines: { color: '#1e222d' } },
  rightPriceScale: { borderVisible: false }, timeScale: { borderVisible: false }, handleScroll: false, handleScale: false,
};
export const CANDLES = { upColor: UP, downColor: DOWN, borderVisible: false, wickUpColor: UP, wickDownColor: DOWN, priceLineVisible: false, lastValueVisible: false };

export interface PriceLine { price: number; color: string; title: string; dashed: boolean }
export interface Marker {
  time: number; position: 'aboveBar' | 'belowBar'; color: string;
  shape: 'arrowUp' | 'arrowDown' | 'circle'; text: string;
}

const sideWord = (s: string) => (s === 'long' ? tr('long') : s === 'short' ? tr('short') : '?');
const PNL = { up: UP, down: DOWN, flat: MUTED };
const sideColor = (s: string) => (s === 'long' ? UP : s === 'short' ? DOWN : MUTED);
/** A stock rebalancing row = a single order (no P&L or exit price — there is no matching exit record). */
export const isOrder = (t: Pick<Trade, 'pnl_usd' | 'exit_price'>) => t.pnl_usd == null && t.exit_price == null;
/** Order rows read 'buy'·'sell' — writing a sell as 'short' makes the sale day read as 'an open short' (12-24 review A5). The side value is kept as is (colour and holding comparison use it). */
export const sideText = (t: Pick<Trade, 'side' | 'pnl_usd' | 'exit_price'>) => (!isOrder(t) ? sideWord(t.side) : t.side === 'long' ? tr('buy') : t.side === 'short' ? tr('sell') : '?');

export function buildPriceLines(positions: Position[]): PriceLine[] {
  const out: PriceLine[] = [];
  for (const p of positions) {
    if (p.entry_price != null) {
      const pct = p.unrealized_pct;
      const c = pnlClass(pct), color = c === 'flat' ? sideColor(p.side) : PNL[c];
      const pnl = pct == null ? '' : ` · ${pnlText(pct, null)}`;
      out.push({ price: p.entry_price, color, title: tr('{side} entry', { side: sideWord(p.side) }) + pnl, dashed: false });
    }
    if (p.sl_price != null) out.push({ price: p.sl_price, color: DOWN, title: tr('Stop'), dashed: true });
    if (p.tp_price != null) out.push({ price: p.tp_price, color: UP, title: tr('Target'), dashed: true });
  }
  return out;
}

export function buildTradeLines(t: Trade): PriceLine[] {
  const out: PriceLine[] = [];
  if (t.entry_price != null) out.push({ price: t.entry_price, color: sideColor(t.side), title: isOrder(t) ? sideText(t) : tr('{side} entry', { side: sideWord(t.side) }), dashed: true });
  if (t.exit_price != null) {
    out.push({ price: t.exit_price, color: PNL[pnlClass(t.pnl_usd ?? t.pnl_pct)], title: tr('Exit'), dashed: true });
  }
  return out;
}

const entryMarker = (time: number, side: string, text: string): Marker =>
  side === 'short'
    ? { time, position: 'aboveBar', color: DOWN, shape: 'arrowDown', text }
    : { time, position: 'belowBar', color: UP, shape: 'arrowUp', text };

/** Text is the side only — adding the time makes nearby trades cover each other (the time is on the x-axis and in the trade table). */
export function buildMarkers(trades: Trade[], positions: Position[], bars: number[]): Marker[] {
  if (!bars.length) return [];
  const first = bars[0];
  const at = (iso: string) => { const s = toSec(iso); return s >= first ? barTime(s, bars) : null; };
  const out: Marker[] = [];
  for (const t of trades) {
    const te = at(t.opened_at), tx = at(t.closed_at);
    // A stock rebalancing row is a single order (entry = exit time, no P&L or exit price) — drawing an 'Exit' dot makes it look sold on the day it was bought (12-24)
    const order = isOrder(t), tested = t.pnl_usd == null && t.pnl_pct != null;      // a tested trade has no dollars: its return at the exit, and the arrow alone at the entry (many stand close together)
    const held = positions.some(p => p.symbol === t.symbol && p.side === t.side && p.opened_at === t.opened_at);
    if (te != null && !(order && held)) out.push(entryMarker(te, t.side, tested ? '' : sideText(t)));      // if that order produced a holding, only the 'holding' mark below (coin trades unchanged)
    if (tx != null && !order) {
      const v = t.pnl_usd ?? 0;
      out.push({ time: tx, position: t.side === 'short' ? 'belowBar' : 'aboveBar',
                 ...(tested ? { color: PNL[pnlClass(t.pnl_pct, 1)], text: `${signed(t.pnl_pct!, 1)}%` }
                   : { color: PNL[pnlClass(v, 0)], text: t.pnl_usd == null ? tr('Exit') : signed(v, 0) }), shape: 'circle' });
    }
  }
  for (const p of positions) {
    const tp = p.opened_at ? at(p.opened_at) : null;
    if (tp != null) out.push(entryMarker(tp, p.side, tr('{side} holding', { side: sideWord(p.side) })));
  }
  return out.sort((a, b) => a.time - b.time);
}

export interface Ohlc { t: number; o: number; h: number; l: number; c: number }
/** The last bar updated with the current price — a new bar if that bar's time has passed. Bar starts are multiples of the interval (UTC), so it sits where the server's next bar will. */
export function liveBar(last: Ohlc, px: number, nowSec: number, tfSec: number): Ohlc {
  if (nowSec >= last.t + tfSec) return { t: Math.floor(nowSec / tfSec) * tfSec, o: px, h: px, l: px, c: px };
  return { t: last.t, o: last.o, h: Math.max(last.h, px), l: Math.min(last.l, px), c: px };
}
/** The bar to continue — the screen-made new bar the server has not sent yet (made) if it belongs to this chart and is later than the last bar received, otherwise the last bar received.
 *  Rebuilding from the received bar every second loses the new bar's high and low right after the bar changes (until the next bar fetch, 12-24 review L9). */
export const liveFrom = (last: Ohlc, made: { id: string; bar: Ohlc } | null, id: string): Ohlc => (made && made.id === id && made.bar.t > last.t ? made.bar : last);

/** Decimal places on the price scale — coins below 1 get about 4 significant digits (so 0.009 is not squashed to 0.01). */
export function pricePrecision(price: number | undefined): number {
  if (!price || price <= 0 || price >= 1) return 2;
  return Math.min(10, Math.ceil(-Math.log10(price)) + 3);
}

/** Initial visible range (logical index) — the last 120 bars (n), or back to 10 bars before an open position's entry if that is earlier. */
export function initialRange(bars: number[], positions: Position[], n = 120): { from: number; to: number } | null {
  if (!bars.length) return null;
  let from = Math.max(0, bars.length - n);
  for (const p of positions) {
    if (!p.opened_at) continue;
    const i = bars.indexOf(barTime(toSec(p.opened_at), bars));
    from = Math.min(from, Math.max(0, i - 10));
  }
  return { from, to: bars.length + 2 };
}
