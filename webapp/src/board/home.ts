/** Home cards — calculations only (sums of values the server gave, sentences from its condition data). */
import { store } from '../lib/storage';
import { srv, t } from '../i18n';
import { reasonKo, sg } from './lib';
import type { JourD, WhyE } from './panels';

const KST = 9 * 3600_000, DAY = 86_400_000;
export type Sum = { pnl: number; n: number };
/** Realised P&L of the trades closed today (KST, from midnight) and in the last 7 and 30 days — trades = the realised-P&L panel's [closed at, P&L] list.
 *  null = a row with no valid time or P&L: one bad row would make every sum wrong, so no sum is shown. */
export function windows(trades: [string, number][], now: number): { today: Sum; d7: Sum; d30: Sum } | null {
  const from = { today: Math.floor((now + KST) / DAY) * DAY - KST, d7: now - 7 * DAY, d30: now - 30 * DAY };
  const out = { today: { pnl: 0, n: 0 }, d7: { pnl: 0, n: 0 }, d30: { pnl: 0, n: 0 } };
  for (const [at, v] of trades) {
    const ms = Date.parse(at);
    if (!Number.isFinite(ms) || typeof v !== 'number' || !Number.isFinite(v)) return null;
    for (const k of ['today', 'd7', 'd30'] as const) if (ms >= from[k]) { out[k].pnl += v; out[k].n += 1; }
  }
  return out;
}

export type Line = { at: string; text: string; tone: '' | 'ok' | 'bad' | 'warn'; rank: number };
/** One sentence about a strategy's last decision. null = nothing to say (stopped — the problems list covers that — or never decided). */
export function whyLine(e: WhyE): Line | null {
  if (e.stale || !e.judged_at) return null;
  if (e.open > 0) return { at: e.judged_at, text: t('{name} — holding a position, so it is not looking for entries', { name: e.label }), tone: 'ok', rank: 2 };
  if (e.block) return { at: e.judged_at, text: t('{name} — new entries paused: {why}', { name: e.label, why: e.block }), tone: 'warn', rank: 2 };
  const i = e.items[0];
  if (!i || i.n <= 0) return null;
  const name = e.total > 1 ? `${srv(e.label)} ${srv(i.who)}` : e.label, miss = i.conds.find(c => c.side === 0);
  if (i.met >= i.n) return { at: e.judged_at, text: t('{name} — all {total} conditions met', { name, total: i.n }), tone: 'ok', rank: 1 };
  return { at: e.judged_at, text: miss ? t('{name} — {met} of {total} conditions met, not entering (missing: {cond})', { name, met: i.met, total: i.n, cond: miss.what })
    : t('{name} — {met} of {total} conditions met, not entering', { name, met: i.met, total: i.n }), tone: '', rank: i.met / i.n };
}
/** Newest first: latest decisions and closed trades; at the same time the strategy closest to entering first. */
export function nowLines(why: WhyE[] | undefined, trades: JourD['trades'] | undefined, max = 4): Line[] {
  const l: Line[] = [...(why ?? []).map(whyLine).filter((x): x is Line => !!x),
    ...(trades ?? []).map(x => ({ at: x.at, text: t('{name} — closed {symbol}: {reason}, {pnl}', { name: x.label, symbol: x.symbol, reason: reasonKo(x.reason), pnl: sg(x.pnl) }), tone: (x.pnl > 0 ? 'ok' : x.pnl < 0 ? 'bad' : '') as Line['tone'], rank: 3 }))];
  return l.sort((a, b) => Date.parse(b.at) - Date.parse(a.at) || b.rank - a.rank).slice(0, max);
}

// ── Which 'Details' sections are open — saved on this device, all closed in a new browser ──
export const OPEN_KEY = 'at.board.open';
export function readOpen(): Record<string, boolean> {
  try { const v = JSON.parse(store.getItem(OPEN_KEY) ?? '{}'); return v && typeof v === 'object' && !Array.isArray(v) ? v : {}; } catch { return {}; }      // a broken saved value = nothing open (it is only a view choice)
}
export const writeOpen = (v: Record<string, boolean>) => store.setItem(OPEN_KEY, JSON.stringify(v));
