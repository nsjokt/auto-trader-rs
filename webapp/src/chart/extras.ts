// Pure logic for the four /app/chart extras (3d) — same behaviour as /tv's tick·sr·alert·compare.
import { pnlClass, signed } from '../lib/format';
import { t as tr } from '../i18n';
import { utcSec, Marker, PNL, snap } from './model';

// ── ⚡Tick: Binance aggTrade → current bar ──
export function tfMs(tf: string): number {
  const m = /^(\d+)([mhdw])$/.exec(tf || '');
  return m ? +m[1] * ({ m: 6e4, h: 36e5, d: 864e5, w: 6048e5 } as Record<string, number>)[m[2]] : 0;
}
export interface TBar { t: number; o: number; h: number; l: number; c: number; v: number }
export function tickBar(prev: TBar | null, tr: { p: number; q: number; T: number }, tf: number): TBar {
  const at = prev ? prev.t * 1000 : 0, t = (at + Math.floor((tr.T - at) / tf) * tf) / 1000;      // count from the previous bar's start — 7-day slices from 1970 land on Thursday, but weekly bars start on Monday
  const b = !prev || prev.t !== t ? { t, o: tr.p, h: tr.p, l: tr.p, c: tr.p, v: 0 } : { ...prev };
  b.c = tr.p; b.h = Math.max(b.h, tr.p); b.l = Math.min(b.l, tr.p); b.v += tr.q;
  return b;
}

// ── 📊 Strategy overlay (/tv srNorm·srApply) ──
export interface SrTrade { ein: number | null; eout: number | null; long: boolean | null; pnl: number; entry: string | null; exit: string | null; order?: boolean }      // order = a single order (stock rebalancing) — no exit or P&L
export function normTrade(ein: string | null, eout: string | null, dir: unknown, pnl: number | null, order = false): SrTrade {
  const d = String(dir ?? '').toLowerCase();
  const long = /long|buy/.test(d) || d === '1' || d === 'l' ? true : /short|sell/.test(d) || d === '-1' || d === 's' ? false : null;
  return { ein: ein ? utcSec(ein) : null, eout: eout ? utcSec(eout) : null, long, pnl: pnl || 0, entry: ein, exit: eout, ...(order ? { order } : {}) };
}
/** One bar's length (seconds) = the shortest of the last 20 gaps. Not computed from the interval text (2h) — the backtest gives grouped bars (interval × group size), and long gaps over weekends or missing bars are not a bar length. With only one bar it is unknown (Infinity). */
export function barSpan(bars: number[]): number {
  let m = Infinity;
  for (let i = Math.max(1, bars.length - 20); i < bars.length; i++) m = Math.min(m, bars[i] - bars[i - 1]);
  return m;
}
/** Snaps the overlay's marks and balance points to bars on the chart (bars = bar start times, ascending seconds; pts = ascending by time).
 *  A point at a time with no bar would add a slot to the time axis, putting later bars and marks in different slots and shifting the replay range taken by bar index (12-25 batch 2 review W-1·W-2).
 *  Points before the first bar or after the last bar ends are dropped — that bar is not on the chart (not attached to an unrelated end bar, X-6). lastOnly = only the last value when a bar has several points (line). */
export function onBars<T extends { time: number }>(pts: T[], bars: number[], lastOnly = false): { pts: T[]; dropped: number } {
  const out: T[] = [], end = bars.length ? bars[bars.length - 1] + barSpan(bars) : -Infinity;      // time the last bar ends
  let dropped = 0;
  for (const p of pts) {
    if (!bars.length || p.time < bars[0] || p.time >= end) { dropped++; continue; }
    const q = { ...p, time: snap(p.time, bars) };
    if (lastOnly && out.length && out[out.length - 1].time === q.time) out[out.length - 1] = q; else out.push(q);
  }
  return { pts: out, dropped };
}
/** Reveal only up to the cursor time. Stats cover everything up to the cursor; markers and equity points only inside the visible window (win) (drawing the whole range stalls replay). */
export function srView(trades: SrTrade[], equity: { ts: number; equity: number }[], cursor: number, win: { f: number; t: number }) {
  const markers: Marker[] = [], done: SrTrade[] = [];
  let wins = 0, cum = 0, orders = 0;
  const inWin = (x: number) => x >= win.f && x <= win.t;
  for (const t of trades) {
    if (t.order && t.ein != null && t.ein <= cursor) orders++;
    if (t.ein != null && t.ein <= cursor && inWin(t.ein)) {
      markers.push(t.long === null ? { time: t.ein, position: 'belowBar', color: '#b2b5be', shape: 'circle', text: '·' }
        : { time: t.ein, position: t.long ? 'belowBar' : 'aboveBar', color: t.long ? '#26a69a' : '#ef5350', shape: t.long ? 'arrowUp' : 'arrowDown', text: t.order ? (t.long ? tr('buy') : tr('sell')) : t.long ? 'L' : 'S' });      // writing an order's sell as 'S' reads as an open short
    }
    if (t.eout != null && t.eout <= cursor) {
      if (inWin(t.eout)) markers.push({ time: t.eout, position: 'aboveBar', color: PNL[pnlClass(t.pnl, 0)], shape: 'circle', text: signed(t.pnl, 0) });
      if (t.pnl > 0) wins++;
      cum += t.pnl; done.push(t);
    }
  }
  markers.sort((a, b) => a.time - b.time);
  const upto = equity.filter(e => e.ts <= cursor);
  return {
    markers, n: done.length, orders, wins, cum, bal: upto.length ? upto[upto.length - 1].equity : null,
    equity: upto.filter(e => inWin(e.ts)).map(e => ({ time: e.ts, value: e.equity })),
    rows: done.slice(-14).reverse(),
  };
}

// ── 🔔 Price alerts ──
export const alertDir = (price: number, last: number | null) => (last != null && price > last ? 'above' : 'below');
export function roundAlert(p: number): number {
  const d = p >= 100 ? 2 : p >= 1 ? 4 : p >= 0.01 ? 6 : 8;
  return +p.toFixed(d);
}

// ── Compare line: first close = 100 ──
export function cmpSeries(o: { t: string; c: number }[]) {
  const base = o[0]?.c;
  return base ? o.map(x => ({ time: utcSec(x.t), value: x.c / base * 100 })) : [];
}
/** Keeps each price line with the series that made it and removes it from that series (removing via the current series orphans it after a candle↔line switch). Empties the array. */
export type PLine = [{ removePriceLine: (l: any) => void }, any];
export function dropLines(arr: PLine[]) {
  for (const [s, l] of arr) { try { s.removePriceLine(l); } catch { /* already gone */ } }
  arr.length = 0;
}
/** Changing the bar type changes the price series (candle ↔ line) — lines on the old series are no longer visible, so the same lines move to the new series. */
export const moveLines = (arr: PLine[], ser: any): PLine[] => arr.splice(0).map(([s, l]) => { const o = l.options(); dropLines([[s, l]]); return [ser, ser.createPriceLine(o)]; });
