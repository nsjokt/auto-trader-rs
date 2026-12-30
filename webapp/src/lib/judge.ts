// Screen helpers for the LLM decision engines (live_judge, live_judge_us).
import { msg, srv, t as tr } from '../i18n';
import type { Seen, SeenFrame, SeenInd } from '../api';
import { condValue } from '../board/lib';
import { kstShort } from '../chart/model';
import { minus, signed } from './format';

export interface Decision { direction?: string; mode?: string; confidence?: number; reason?: string }
const SIDE: Record<string, string> = { long: msg('long'), short: msg('short'), flat: msg('idle') };
export function decisionRows(d: Record<string, Decision>) {
  const rank = (x: Decision) => (x.direction === 'long' ? 0 : x.direction === 'short' ? 1 : 2);
  return Object.entries(d || {}).sort(([a, x], [b, y]) => rank(x) - rank(y) || a.localeCompare(b))
    .map(([coin, x]) => ({ coin, side: SIDE[x.direction || 'flat'] != null ? tr(SIDE[x.direction || 'flat']) : x.direction ?? tr('idle'), mode: x.mode || '', confidence: x.confidence ?? null, reason: x.reason || '' }));
}
/** Coin cycle = UTC time → KST, US = session date (read as UTC midnight it showed as 09:00 KST — the 12-10 trap). */
export function cycleLabel(c: string | null | undefined, us: boolean): string {
  if (!c) return '—';
  return us ? tr('{date} after the US session close', { date: c.slice(0, 10) }) : `${kstShort(c)} KST`;
}

// ── Visualisation (12-11 user: 'graphs and tables rather than text') ──
/** Cycle name → UTC seconds. US = 'YYYY-MM-DD' (session date, as UTC midnight), coin = ISO time. */
export const cycleSec = (c: string) => Math.floor(Date.parse(c.length === 10 ? `${c}T00:00:00Z` : c) / 1000);
/** Decision map column name: US = 'MM-DD', coin = 'MM-DD HH h' (KST). */
export function cycleShort(c: string, us: boolean): string {
  if (us) return c.slice(5, 10);
  const k = new Date((cycleSec(c) + 9 * 3600) * 1000).toISOString();
  return tr('{date} {hh}h', { date: k.slice(5, 10), hh: k.slice(11, 13) });
}
/** Cell colour = side (long green, short red, idle grey dot), strength = confidence 1–3. No cell = failure or no record. */
export function cellLook(x: { d: string; c: number | null } | undefined): { bg: string; txt: string } {
  if (!x) return { bg: 'transparent', txt: '' };
  const a = Math.round((0.1 + 0.3 * Math.min(3, Math.max(1, x.c ?? 1))) * 10) / 10;
  if (x.d === 'long') return { bg: `rgba(38,166,154,${a})`, txt: tr('long') };
  if (x.d === 'short') return { bg: `rgba(239,83,80,${a})`, txt: tr('short') };
  return { bg: 'transparent', txt: '·' };
}
/** Total P&L points: ascending time, the last value for a repeated time (lightweight-charts rejects two points at one time). */
export function equityPoints(eq: { cycle: string; total: number | null }[]) {
  const m = new Map<number, number>();
  for (const p of eq) if (p.total != null) m.set(cycleSec(p.cycle), p.total);      // null = that cycle's value is unknown
  return [...m.entries()].sort((a, b) => a[0] - b[0]).map(([time, value]) => ({ time, value }));
}
/** P&L chart axis label (seconds → US 'MM-DD', coin 'MM-DD HH h' KST). */
export const secLabel = (sec: number, us: boolean) =>
  cycleShort(us ? new Date(sec * 1000).toISOString().slice(0, 10) : new Date(sec * 1000).toISOString(), us);

// ── The data one decision saw at the time ──
/** The neighbouring cell an arrow key points to in the decision map. */
export function nextCell(td: HTMLTableCellElement | null, key: string): Element | null | undefined {
  const tr = td?.parentElement;
  return key === 'ArrowLeft' ? td?.previousElementSibling : key === 'ArrowRight' ? td?.nextElementSibling
    : key === 'ArrowUp' ? tr?.previousElementSibling?.children[td!.cellIndex] : key === 'ArrowDown' ? tr?.nextElementSibling?.children[td!.cellIndex] : null;
}
export const seenBars = (f: SeenFrame) => f.bars.map(b => ({ time: b[0], open: b[1], high: b[2], low: b[3], close: b[4] }));
/** Visible range = all bars + empty room on the right (one per eight bars, at least two), so the 'decision' label over the last bar is not cut by the scale — fitContent fits without the trailing empty bars. */
export const seenRange = (n: number) => ({ from: -0.5, to: n - 0.5 + Math.max(2, Math.ceil(n / 8)) });
/** Values the server computed from those bars. null = not enough bars (not 0). */
export function indRows(x: SeenInd): [string, string][] {
  const t = (v: number | null, f: (v: number) => string) => (v == null ? tr('not enough bars') : f(v)), pct = (v: number) => `${signed(v, 2)}%`;
  return [['RSI14', t(x.rsi, v => v.toFixed(1))], [tr('MACD histogram (12·26·9)'), t(x.macd_hist, v => minus(condValue(v)))], [tr('ATR14 ÷ close'), t(x.atr_pct, v => `${v.toFixed(2)}%`)],
    [tr('EMA20 to close'), t(x.ema20_pct, pct)], [tr('EMA50 to close'), t(x.ema50_pct, pct)], ['Supertrend(10, 3)', x.supertrend === 'up' ? tr('up') : x.supertrend === 'down' ? tr('down') : x.supertrend === 'unset' ? tr('unknown from these bars') : tr('not enough bars')]];
}
const MACRO: Record<string, string> = { '^VIX': msg('Volatility index (VIX)'), '^TNX': msg('US 10-year yield'), 'DX-Y.NYB': msg('Dollar index') };
/** Numbers the model saw besides the bars. A missing value is 'none'. */
export function factRows(d: Seen, us: boolean): [string, string][] {
  const t = (v: number | null | undefined, f: (v: number) => string) => (v == null ? tr('none') : minus(f(v)));
  if (us) return [...(d.macro ?? []).map(([k, v]): [string, string] => [MACRO[k] != null ? tr(MACRO[k]) : k, t(v, v => v.toFixed(2))]), [tr('Next earnings report'), d.next_earnings ?? tr('none')]];
  return [[tr('Funding'), t(d.funding, v => `${+(v * 100).toFixed(6)}%`)], [tr('Open interest'), t(d.oi, v => `${Math.round(v).toLocaleString('en-US')} ${d.coin}`)], [tr('Long ÷ short accounts'), t(d.long_short, v => v.toFixed(2))],
    [tr('Fear & greed'), d.fear_greed ? `${d.fear_greed.value}${d.fear_greed.label ? ` · ${srv(d.fear_greed.label)}` : ''}` : tr('none')]];
}
