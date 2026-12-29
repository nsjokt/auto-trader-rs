// Pure /app/chart logic — ports of the same-named behaviour in /tv (dashboard/tv_live.html). Tested without a screen.
import { pnlClass, pnlText, signed, usd } from '../lib/format';
import { dayOnly, holdFrom } from '../lib/time';
import { msg, t as tr } from '../i18n';
export interface Bar { t: string; o: number; h: number; l: number; c: number; v: number }

/** API time (may lack 'Z') → UTC seconds. */
export function utcSec(s: string): number {
  const x = /[zZ]|[+-]\d\d:\d\d$/.test(s) ? s : s + 'Z';
  return Math.floor(Date.parse(x) / 1000);
}
const pad = (n: number) => String(n).padStart(2, '0');
export function kstShort(s: string): string {
  const d = new Date((utcSec(s) + 9 * 3600) * 1000);
  return `${pad(d.getUTCMonth() + 1)}/${pad(d.getUTCDate())} ${pad(d.getUTCHours())}:${pad(d.getUTCMinutes())}`;
}
/** Holding time — computed in the same one place as the engine screen (lib/time holdFrom). When it was rounded separately here, the same holding read 'day 23' on the engine screen and 'day 24' on the chart screen. */
export const holdTxt = (s: string, nowSec = Date.now() / 1000, dateOnly = false): string => holdFrom(utcSec(s), nowSec, dateOnly);

/** The same t is replaced by the add side; sorted by time, no duplicates. */
export function mergeByTime<T extends { t: string }>(old: T[], add: T[]): T[] {
  const m = new Map(old.map(b => [utcSec(b.t), b]));      // by time, not text — a bar built from ⚡fills and a server bar are the same bar even if their time strings differ
  add.forEach(b => m.set(utcSec(b.t), b));
  return [...m.values()].sort((a, b) => utcSec(a.t) - utcSec(b.t));
}

export interface LazyState { loading: boolean; noMore: boolean; emptyUntil: number; from: number; n: number }
/** Whether to load more past bars (/tv maybeLazyLoad): within 8 bars of the left edge · not already loading · 60-second pause after an empty answer · stop if unsupported. */
export function lazyDecision(s: LazyState, nowMs: number): 'fetch' | 'wait' | 'stop' {
  if (s.noMore) return 'stop';
  if (s.loading || nowMs < s.emptyUntil || s.n < 10 || s.from > 8) return 'wait';
  return 'fetch';
}

// ── Indicators (computed by the server's /api/indicators/compute — called by chart_view.js) ──
export type Cfg = Record<string, number | string>;
export type Show = Record<string, boolean>;
export const DEFAULT_CFG: Cfg = {
  fast: 15, slow: 200, maType: 'HMA', bbLen: 15, bbMult: 1.5, dc: 30, sarS: 0.2, sarI: 0.06, sarM: 0.55, adx: 20,
  mF: 19, mS: 59, mSig: 14, rsi: 14, stoK: 14, stoSmooth: 3, stoD: 3, atr: 14, vwap: 20, supAtr: 10, supMult: 3,
  cci: 20, willr: 14, mfi: 14,
};
export const DEFAULT_SHOW: Show = {
  ma: true, bb: true, dc: false, sar: true, adx: true, macd: true, vol: true, tr: true, vwap: false, st: false,
  rsi: false, stoch: false, atr: false, obv: false, cci: false, willr: false, mfi: false, xr: false,
};
interface P { p: string; l: string; min?: number; max?: number; step?: number; sel?: string[] }
const n = (p: string, l: string, min: number, max: number, step = 1): P => ({ p, l, min, max, step });
export const IND_DEFS: { k: string; name: string; ps: P[] }[] = [
  { k: 'ma', name: msg('Moving average'), ps: [n('fast', msg('Fast length'), 1, 400), n('slow', msg('Slow length'), 1, 400), { p: 'maType', l: msg('Type'), sel: ['HMA', 'EMA', 'SMA'] }] },
  { k: 'bb', name: msg('Bollinger Bands'), ps: [n('bbLen', msg('Length'), 1, 200), n('bbMult', msg('Std-dev multiplier'), 0.1, 5, 0.1)] },
  { k: 'dc', name: msg('Donchian channel'), ps: [n('dc', msg('Period'), 1, 200)] },
  { k: 'sar', name: 'Parabolic SAR', ps: [n('sarS', msg('Start AF'), 0.001, 1, 0.001), n('sarI', msg('Step AF'), 0.001, 1, 0.001), n('sarM', msg('Max AF'), 0.01, 2, 0.01)] },
  { k: 'vwap', name: 'VWAP', ps: [n('vwap', msg('Period'), 1, 500)] },
  { k: 'st', name: 'Supertrend', ps: [n('supAtr', msg('ATR period'), 1, 100), n('supMult', msg('Multiplier'), 0.5, 10, 0.1)] },
  { k: 'adx', name: 'ADX/DI', ps: [n('adx', msg('Period'), 1, 100)] },
  { k: 'macd', name: 'MACD', ps: [n('mF', msg('Fast EMA'), 1, 200), n('mS', msg('Slow EMA'), 1, 200), n('mSig', msg('Signal'), 1, 100)] },
  { k: 'rsi', name: 'RSI', ps: [n('rsi', msg('Period'), 1, 100)] },
  { k: 'stoch', name: 'Stochastic', ps: [n('stoK', msg('%K period'), 1, 100), n('stoSmooth', msg('%K smoothing'), 1, 50), n('stoD', msg('%D period'), 1, 50)] },
  { k: 'atr', name: 'ATR', ps: [n('atr', msg('Period'), 1, 100)] },
  { k: 'obv', name: 'OBV', ps: [] },
  { k: 'cci', name: 'CCI', ps: [n('cci', msg('Period'), 1, 100)] },
  { k: 'willr', name: 'Williams %R', ps: [n('willr', msg('Period'), 1, 100)] },
  { k: 'mfi', name: 'MFI', ps: [n('mfi', msg('Period'), 1, 100)] },
  { k: 'xr', name: msg('Expected range (BTC·ETH·SOL 2h bars)'), ps: [] },
  { k: 'vol', name: msg('Volume'), ps: [] },
  { k: 'tr', name: msg('Show past trades'), ps: [] },
];
// Presets named after private strategies live in src/private (M107.3) — absent in the public copy; theirs come first, as before.
const priv = Object.values(import.meta.glob<{ PRESETS: Record<string, string[]>; STRAT_PRESET: Record<string, string> }>('../private/presets.ts', { eager: true }))[0];
export const PRESETS: Record<string, string[]> = {
  ...priv?.PRESETS,
  momentum: ['rsi', 'stoch', 'macd', 'vol', 'tr'],
  volflow: ['vwap', 'obv', 'mfi', 'vol', 'tr'],
  clean: ['vol', 'tr'],
};
// M84: the server sends the strategy declaration's chart_preset (/api/live/strategies preset). This table is the fallback when the server gives none (old server · a retired engine outside the declarations).
export const STRAT_PRESET: Record<string, string> = {
  ...priv?.STRAT_PRESET, directional: 'momentum',
};
export function presetFor(k: string, meta?: { preset?: string }): string | undefined {
  const p = meta?.preset;
  return p && p in PRESETS ? p : STRAT_PRESET[k];
}
export function applyPreset(show: Show, keys: string[]): Show {
  return Object.fromEntries(Object.keys(show).map(k => [k, keys.includes(k)]));
}
export function indFromCfg(C: Cfg, S: Show) {
  return {
    ma1: { show: S.ma, period: C.fast, ma_type: C.maType }, ma2: { show: S.ma, period: C.slow, ma_type: C.maType },
    bb: { show: S.bb, period: C.bbLen, std: C.bbMult }, dc: { show: S.dc, period: C.dc },
    sar: { show: S.sar, start: C.sarS, inc: C.sarI, max: C.sarM }, vwap: { show: S.vwap, period: C.vwap },
    st: { show: S.st, period: C.supAtr, multiplier: C.supMult }, adx: { show: S.adx, period: C.adx },
    macd: { show: S.macd, fast: C.mF, slow: C.mS, signal: C.mSig }, rsi: { show: S.rsi, period: C.rsi },
    stoch: { show: S.stoch, k: C.stoK, smooth: C.stoSmooth, d: C.stoD }, atr: { show: S.atr, period: C.atr },
    obv: { show: S.obv }, cci: { show: S.cci, period: C.cci }, willr: { show: S.willr, period: C.willr },
    mfi: { show: S.mfi, period: C.mfi }, xr: { show: S.xr },
  };
}
export const IND_KEY = 'tvchart.ind.v1';   // same key and format as /tv — settings carry over in the same browser
export interface IndState { cfg: Cfg; show: Show; chartType: string; logScale: boolean }
export function loadInd(st: Pick<Storage, 'getItem'>): IndState {
  const r: IndState = { cfg: { ...DEFAULT_CFG }, show: { ...DEFAULT_SHOW }, chartType: 'candle', logScale: false };
  try {
    const s = JSON.parse(st.getItem(IND_KEY) || 'null');
    if (s) {
      Object.assign(r.cfg, s.CFG || {}); Object.assign(r.show, s.show || {});
      if (typeof s.chartType === 'string') r.chartType = s.chartType;
      if (typeof s.logScale === 'boolean') r.logScale = s.logScale;
    }
  } catch { /* broken saved value = defaults */ }
  return r;
}
export function saveInd(st: Pick<Storage, 'setItem'>, s: IndState) {
  try { st.setItem(IND_KEY, JSON.stringify({ CFG: s.cfg, show: s.show, chartType: s.chartType, logScale: s.logScale })); } catch { /* save failure ignored */ }
}

// ── Position and trade overlay (/tv loadBotOverlay) ──
export interface LivePos { side: string; entry_price?: number | null; sl_price?: number | null; tp_price?: number | null; size_usd?: number | null; opened_at?: string | null; mark?: number | null; error?: string; price_error?: string }
export interface BotTrade { side?: string; trade_type?: string; opened_at?: string | null; closed_at?: string | null; pnl_usd?: number | null }
export interface Marker { time: number; position: 'belowBar' | 'aboveBar'; color: string; shape: 'arrowUp' | 'arrowDown' | 'circle'; text: string }
export interface Line { price: number; color: string; lineWidth: 1 | 2; lineStyle: 0 | 2; title: string }
const G = '#26a69a', R = '#ef5350';
export function snap(sec: number, bars: number[]): number {
  let lo = 0, hi = bars.length - 1, k = -1;
  while (lo <= hi) { const m = (lo + hi) >> 1; if (bars[m] <= sec) { k = m; lo = m + 1; } else hi = m - 1; }
  return k < 0 ? sec : bars[k];
}
/** mark = the server's "current price of the symbol actually traded". When present, valuation uses only that — valuing a futures position on the screen's spot bars gets P&L wrong on days the two diverge (12-24 DIA short). Not received (null) = blank; key absent (old position) = last, as before. */
export function posPnlPct(p: { side: string; entry_price?: number | null; mark?: number | null }, last: number | null | undefined): number | null {
  const px = p.mark !== undefined ? p.mark : last;
  if (!p.entry_price || !px || (p.side !== 'long' && p.side !== 'short')) return null;
  return (p.side === 'long' ? 1 : -1) * (px / p.entry_price - 1) * 100;
}
/** Distance to the stop (from the current price) and the P&L if it is hit (from the entry price, before fees and funding). Parts with unknown values are left unsaid. */
export function stopText(p: { side: string; entry_price?: number | null; size_usd?: number | null }, stop: number | null | undefined, last: number | null | undefined): string {
  if (!stop || !p.entry_price || !p.size_usd || (p.side !== 'long' && p.side !== 'short')) return '';
  const hit = usd((p.side === 'long' ? 1 : -1) * (stop / p.entry_price - 1) * p.size_usd);
  return last ? tr('{pct}% from now · {pnl} if hit', { pct: signed((stop / last - 1) * 100, 1), pnl: hit }) : tr('{pnl} if hit', { pnl: hit });
}
/** A 200 answer carrying {error} = failure. Used as is, something unreadable would show as 'no holdings'·'+$0' (12-24 D-1). */
export function okOrThrow<T>(d: T): T {
  const e = (d as { error?: unknown } | null)?.error;
  if (e) throw new Error(String(e));
  return d;
}
/** A row that is a single order (stock rebalancing) — no exit record and no per-trade P&L. Not drawn as '+0.00'·'S' like a finished trade (12-24 review O1·O2). */
export const isBotOrder = (t: BotTrade) => t.pnl_usd == null && !t.closed_at;
/** Side word for an order row — the server gives an order row's side in trade_type ('buy'/'sell') (no side). A sell is not written as 'short'. */
export const orderWord = (t: BotTrade) => (/long|buy/.test(String(t.side || t.trade_type || '').toLowerCase()) ? tr('buy') : tr('sell'));
export const PNL = { up: G, down: R, flat: '#b2b5be' };      // P&L colour = sign of the number shown (pnlClass)
/** Position lines always (12-09); past-trade markers only when showTrades. bars = bar start times (seconds, ascending). */
export function overlayFor(pos: LivePos[], trades: BotTrade[], last: number | null, bars: number[], showTrades: boolean, dateOnly = false) {      // dateOnly = stock (only the entry date is known)
  const markers: Marker[] = [], lines: Line[] = [];
  if (showTrades) trades.forEach(t => {
    const lng = /long|buy/.test(String(t.side || t.trade_type || '').toLowerCase()), pnl = t.pnl_usd || 0;
    const order = isBotOrder(t);      // writing a sell as 'S' (short) reads as an open short (12-24 review O1)
    if (t.opened_at) markers.push({ time: snap(utcSec(t.opened_at), bars), position: lng ? 'belowBar' : 'aboveBar', color: lng ? G : R, shape: lng ? 'arrowUp' : 'arrowDown', text: order ? (lng ? tr('buy') : tr('sell')) : lng ? 'L' : 'S' });
    if (t.closed_at) markers.push({ time: snap(utcSec(t.closed_at), bars), position: 'aboveBar', color: PNL[pnlClass(pnl, 0)], shape: 'circle', text: t.pnl_usd == null ? tr('Exit') : signed(pnl, 0) });      // an exit with unknown P&L is not written as '+0'
  });
  pos.forEach(p => {
    const lng = p.side === 'long', u = posPnlPct(p, last);
    const c = pnlClass(u), col = c === 'flat' ? (lng ? G : R) : PNL[c], nm = lng ? tr('long') : tr('short');
    const pl = u == null ? '' : ` ${pnlText(u, null)}`;
    if (p.entry_price) {
      lines.push({ price: +p.entry_price, color: col, lineWidth: 2, lineStyle: 0, title: tr('{side} entry', { side: nm }) + pl });
      if (p.opened_at) markers.push({ time: snap(utcSec(p.opened_at), bars), position: lng ? 'belowBar' : 'aboveBar', color: col, shape: lng ? 'arrowUp' : 'arrowDown', text: tr('{side} entry {when}', { side: nm, when: dateOnly ? dayOnly(p.opened_at) : kstShort(p.opened_at) }) });
    }
    if (p.sl_price) lines.push({ price: +p.sl_price, color: R, lineWidth: 1, lineStyle: 2, title: tr('Stop') });
    if (p.tp_price) lines.push({ price: +p.tp_price, color: G, lineWidth: 1, lineStyle: 2, title: tr('Target') });
  });
  markers.sort((a, b) => a.time - b.time);
  return { markers, lines };
}

// ── Selection ──
export function parseDeepLink(search: string) {
  const q = new URLSearchParams(search);
  return { strat: q.get('strat'), coin: q.get('coin'), ex: q.get('ex'), tf: q.get('tf'), parity: q.get('parity') === '1' };
}
export function stratForEngine(engine: string, strats: string[]): string | null {
  return [...strats].sort((a, b) => b.length - a.length).find(k => engine.startsWith(k)) ?? null;
}
export function coinOf(sym: string): string {
  return sym.match(/KRW-([A-Z0-9]+)/)?.[1] ?? sym.match(/([A-Z0-9]+)USDT/)?.[1] ?? sym;
}
// Price text follows the one rule shared with the chart legend (dashboard/chart_tools.js px) — below 1, 6 significant digits. When it was cut to 6 decimals, the same value read 0.00000351 in the legend · 0.000004 in the next cell (12-25 batch 2 review N-5). That the two functions agree: review/ui_n7_format.test.tsx
export function fmtPx(x: number | null | undefined): string {
  if (x == null || !isFinite(+x)) return '–';
  const v = +x, a = Math.abs(v); return String(+(a >= 100 ? v.toFixed(2) : a >= 1 ? v.toFixed(4) : v.toPrecision(6)));
}

/** Price in tables and cards: fmtPx's digits + thousands separators (missing value = '—'). */
export const priceCell = (x: number | null | undefined): string => (x == null || !isFinite(+x) ? '—' : Number(fmtPx(x)).toLocaleString(undefined, { maximumFractionDigits: 12 }));

/** Do the bars on the chart lack a time of day (stock daily·weekly·monthly bars)? Decided by the bars' owner (barsKey = mode|strategy|symbol|exchange|interval), not by what is selected — if the new symbol's bars fail, the previous symbol's bars remain. */
export const dateOnlyBars = (barsKey: string, itv: string): boolean => barsKey.split('|')[3] === 'equity' && !/[mh]$/.test(itv);

// ── Replay (/tv rplStart·rplRangeTo): data unchanged, only the visible range moves one bar at a time ──
export const RPL_VIEW = 90, RPL_MS = 200;
export const replayStart = (n: number) => Math.min(60, n - 1);
export function replayRange(i: number, n: number) {
  const to = Math.min(i, n - 1) + 1.5;
  return { from: to - RPL_VIEW, to };
}

// ── Drawing tool buttons (keys = dashboard/chart_tools.js MODES — a new tool = an entry in that registry + one button line here) ──
// group: main = always shown, more = expanded under 'More' (most used go in main)
export const DRAW_TOOLS: { k: string; label: string; title: string; group: 'main' | 'more' }[] = [
  { k: 't', label: '╱', title: msg('Trend line (2 points)'), group: 'main' }, { k: 'h', label: '─', title: msg('Horizontal line'), group: 'main' },
  { k: 'hr', label: '→', title: msg('Horizontal ray (to the right)'), group: 'main' }, { k: 'f', label: 'Fib', title: msg('Fibonacci retracement (2 points)'), group: 'main' },
  { k: 'pos', label: '⇅', title: msg('Long·short position (entry → stop → target, shows risk/reward)'), group: 'main' }, { k: 'r', label: '▭', title: msg('Box (2 points)'), group: 'main' },
  { k: 'x', label: 'T', title: msg('Text'), group: 'main' }, { k: 'measure', label: '📏', title: msg('Measure (2 points: % · bar count)'), group: 'main' },
  { k: 'v', label: '│', title: msg('Vertical line'), group: 'more' }, { k: 'ray', label: '⟍', title: msg('Ray (2 points, extended one way)'), group: 'more' },
  { k: 'ext', label: '⟷', title: msg('Extended line (2 points, extended both ways)'), group: 'more' }, { k: 'c', label: '⫽', title: msg('Parallel channel (3 points)'), group: 'more' },
];
