/** What the user picked on the Board (symbol, bar interval, lists, hidden panels) — saved on this device (browser) only. Pure functions only (under test). */
import { t } from '../i18n';
export interface Pick { coin: string; tf: string; watch: string[] | null; heat: string[] | null; hidden: string[] }
/** What can be picked, as the server reports it (dashboard/board.py universe) — only symbols the quotes service collects. */
export interface Universe { coins: string[]; okx: string[]; tfs: string[]; watch: string[]; heat: string[] }
export const PICK_KEY = 'board_pick_v1';
export const DEFAULT: Pick = { coin: 'SOL', tf: '2h', watch: null, heat: null, hidden: [] };

const strs = (v: unknown): string[] | null => (Array.isArray(v) && v.every(x => typeof x === 'string') ? [...new Set(v as string[])] : null);
/** Saved text → picks. A broken or wrongly shaped value resets only that item to its default. */
export function loadPick(raw: string | null): Pick {
  let o: Record<string, unknown> = {};
  try { const v = JSON.parse(raw ?? ''); if (v && typeof v === 'object') o = v; } catch { /* first visit or a broken value */ }
  return { coin: typeof o.coin === 'string' && o.coin ? o.coin : DEFAULT.coin, tf: typeof o.tf === 'string' && o.tf ? o.tf : DEFAULT.tf,
    watch: strs(o.watch), heat: strs(o.heat), hidden: strs(o.hidden) ?? [] };
}
/** Fits picks to what can be picked: a symbol or interval that left the list goes back to the default (the server refuses values outside the list). Saved lists are not touched — a symbol shows again when it comes back. */
export function fit(p: Pick, u: Universe): Pick {
  const coin = u.coins.includes(p.coin) ? p.coin : u.coins.includes(DEFAULT.coin) ? DEFAULT.coin : u.coins[0] ?? p.coin;
  const tf = u.tfs.includes(p.tf) ? p.tf : u.tfs.includes(DEFAULT.tf) ? DEFAULT.tf : u.tfs[0] ?? p.tf;
  return coin === p.coin && tf === p.tf ? p : { ...p, coin, tf };
}
/** Values to attach to the watchlist and movers panel requests — a list never edited is not sent (server default list). */
export const marketQuery = (p: Pick): Record<string, string> => ({ ...(p.watch ? { watch: p.watch.join(',') } : {}), ...(p.heat ? { heat: p.heat.join(',') } : {}) });
/** The exchange name the server put in its answer, in screen words. */
export const venueKo = (v: string | undefined) => (v === 'BINANCE' ? t('Binance') : v ?? '');
const UNIT: Record<string, number> = { m: 60, h: 3600, d: 86400 };
/** '2h' → 7200. An unknown shape gives 0 (no live bar updates). */
export const tfSec = (tf: string) => { const m = /^(\d+)([mhd])$/.exec(tf); return m ? Number(m[1]) * UNIT[m[2]] : 0; };
export const tfKo = (tf: string) => tf.replace('m', t('m')).replace('h', t('h')).replace('d', t('d'));
