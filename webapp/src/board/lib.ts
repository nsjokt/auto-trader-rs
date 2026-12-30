/** Board calculation helpers — drawing only (P&L only adds up the values the server gave). */
import { pnlClass, signed } from '../lib/format';
import type { KeyboardEvent } from 'react';
import { msg, srv, t } from '../i18n';
export type Pt = [number, number];
export const scale = (d0: number, d1: number, r0: number, r1: number) => (v: number) => (d1 === d0 ? (r0 + r1) / 2 : r0 + ((v - d0) / (d1 - d0)) * (r1 - r0));
export const poly = (p: Pt[]) => p.map(q => `${q[0].toFixed(1)},${q[1].toFixed(1)}`).join(' ');
export const extent = (v: number[]): [number, number] => [Math.min(...v), Math.max(...v)];
/** [time, P&L] → [ms, total]. */
export function cumulate(t: [string, number][]): Pt[] {
  let s = 0;
  return t.map(([at, v]) => [Date.parse(at), (s += v)]);
}
/** Step-curve path (moves only when a trade happened). */
export function steps(p: Pt[], x: (v: number) => number, y: (v: number) => number, x0: number, x1: number): string {
  return `M${x(x0).toFixed(1)} ${y(0).toFixed(1)}` + p.map(q => `H${x(q[0]).toFixed(1)}V${y(q[1]).toFixed(1)}`).join('') + `H${x(x1).toFixed(1)}`;
}
export const price = (v: number | null | undefined) =>
  v == null ? '—' : v >= 1000 ? Math.round(v).toLocaleString('en-US') : v >= 10 ? v.toFixed(2) : v.toPrecision(4);
/** Condition value and threshold: digits chosen by size (from funding 0.0001 up to the bitcoin price). */
export const condValue = (v: number | null | undefined) =>
  v == null ? t('none') : v === 0 ? '0' : Math.abs(v) >= 1000 ? Math.round(v).toLocaleString('en-US') : Math.abs(v) >= 0.01 ? String(Number(v.toFixed(Math.abs(v) >= 10 ? 2 : 3))) : v.toFixed(5);
/** Decimal places of order-book and fill prices = the longest among the values received (the tick size). With a fixed 2 places every order-book level of a sub-$1 symbol shows as the same value. */
export const decimals = (v: number[]) => Math.min(8, Math.max(0, ...v.map(x => (String(x).split('.')[1] ?? '').length)));
/** Quantity: large values shortened by thousands, small ones to 3 significant digits (so 0.52 does not show as 1). */
export const qty = (v: number) => (v >= 10_000 ? `${(v / 1000).toFixed(0)}k` : v >= 1000 ? `${(v / 1000).toFixed(1)}k` : v >= 100 ? String(Math.round(v)) : String(Number(v.toPrecision(3))));
export const sg = (v: number | null | undefined, d = 2, unit = '') => (v == null ? '—' : signed(v, d) + unit);
/** P&L colour — by the sign of the 2 decimals sg shows. */
export const tone = (v: number | null | undefined) => ({ up: 'ok', down: 'bad', flat: 'm' })[pnlClass(v)];
/** Age label for a value received a while ago. */
export const ageText = (iso: string, now: number) => {
  const s = Math.max(0, Math.round((now - Date.parse(iso)) / 1000));
  return s < 90 ? t('{n}s ago', { n: s }) : s < 5400 ? t('{n} min ago', { n: Math.round(s / 60) }) : t('{n} h ago', { n: Math.round(s / 3600) });
};
const REASON: Record<string, string> = { manual_close: msg('Closed by hand'), stop_loss: msg('Stop'), tp_trail: msg('Target'), take_profit: msg('Target'), time_stop: msg('Time limit'), sma_exit: msg('Trend broken'), catastrophic_sl: msg('Emergency stop'), liquidated: msg('Liquidated'),
  stop: msg('Stop'), tp: msg('Target'), trail: msg('Trailing target'), time: msg('Time limit'), signal: msg('Decision changed'), rebalance: msg('Rebalance') };      // second line = LLM decision ledger (scripts/live_judge/book.py) · stock rebalancing
export const reasonKo = (r: string | null) => (!r ? '—' : r.startsWith('stop_loss') ? t('Stop') : r.startsWith('calendar') || r.startsWith('time_') ? t('Expiry') : REASON[r] ? t(REASON[r]) : srv(r));
const WORD: Record<string, string> = { ok: msg('normal'), failed: msg('Failed'), partial: msg('partly failed'), active: msg('Active'), paused: msg('Paused'), off: msg('Off'), none: msg('None'), bad: msg('mismatch'), stale: msg('late'), error: msg('error'),
  trend: msg('trend'), revert: msg('reversion'), flat: msg('Flat'), long: msg('Long'), short: msg('Short'), swing: msg('hedge'), equity: msg('stock') };
/** Code values that used to appear on screen as is (state, parity, mode, side) → words. Unknown values pass through, a missing one is a dash. */
export const ko = (s: string | null | undefined) => (!s ? '—' : WORD[s] ? t(WORD[s]) : srv(s));
const BLOCK: Record<string, string> = { TRADING_HALTED: msg('Fully paused'), TRADING_REDUCING: msg('Taking reduce-only orders'), RATE_LIMIT_EXCEEDED: msg('Over the 1-minute order limit'), SIZE_INVALID: msg('Order amount error'),
  COIN_NOTIONAL_EXCEEDED: msg('Over the per-coin limit'), STRATEGY_POSITIONS_EXCEEDED: msg('Strategy position count limit'), LIMITS_UNAVAILABLE: msg('Cannot check limits'), LEDGER_ERROR: msg('Ledger error'), BAD_REQUEST: msg('Bad request') };
/** Reason for a blocked entry: standard codes (core/risk_manager.BLOCK_CODES) into words; old records with no code show their text (from the language pack; one old English phrase is spelled out). */
export const blockKo = (code: string | null, reason: string) => (code ? (BLOCK[code] ? t(BLOCK[code]) : code) : srv(reason.replace(/BTC 24h drop (\S+) — emergency pause/, t('BTC 24h drop $1 — new entries paused'))));
/** US regular session = New York 09:30~16:00 as KST hours (decimal, daylight saving applied). */
export function usSession(now: Date): [number, number] {
  const ny = Number(new Intl.DateTimeFormat('en-US', { timeZone: 'America/New_York', hour: 'numeric', hourCycle: 'h23' }).format(now));
  const kr = Number(new Intl.DateTimeFormat('en-US', { timeZone: 'Asia/Seoul', hour: 'numeric', hourCycle: 'h23' }).format(now));
  const gap = (kr - ny + 24) % 24;
  return [9.5 + gap, 16 + gap];
}
/** Largest amount a manual order can take. The engine accepts up to 99.5% of the balance (0.5% = fee share) and the balance on screen is rounded to cents, so half a cent is taken off first — otherwise the engine could refuse the maximum the screen states (real balance $499.996 → screen $500.00 → the old formula's $497.50 exceeds the engine limit $497.496). */
export const orderRoom = (cash: number) => Math.max(0, Math.floor((cash - 0.005) * 99.5) / 100);

/** Clickable rows and cells (keyboard too). Table rows use keys — calling them buttons stops screen readers from reading the cells. */
export const keys = (f: () => void) => ({ tabIndex: 0, onClick: f, onKeyDown: (e: KeyboardEvent) => { if (e.target === e.currentTarget && (e.key === 'Enter' || e.key === ' ')) { e.preventDefault(); f(); } } });      // a key pressed on an inner button (✕) belongs to that button (12-24 review L6)
export const press = (f: () => void) => ({ role: 'button', ...keys(f) });
