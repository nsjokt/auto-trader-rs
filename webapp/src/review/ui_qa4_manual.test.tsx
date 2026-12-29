// Reviewer tests from screen review round 4 (2026-12-25) folded in — verdict results/m91_review/ui/qa4/verdict.md.
// Control test for the manual order form following the symbol (L4). The reviewer's B6 was left out as an unreachable case.
// Runs the real source of the manual order form Body with fake useState/useEffect.
import { expect, it, vi } from 'vitest';
const H = vi.hoisted(() => ({ i: 0, slots: [] as any[], pend: [] as (() => void)[], coin: 'SOL' }));
vi.mock('react', async orig => {
  const R = await orig<any>();
  return { ...R, default: R,
    useState: (v: any) => { const k = H.i++; if (!(k in H.slots)) H.slots[k] = typeof v === 'function' ? v() : v; return [H.slots[k], (x: any) => { H.slots[k] = x; }]; },
    useEffect: (f: any, d: any[]) => { const k = H.i++, p = H.slots[k]; if (!p || d.some((x, j) => !Object.is(x, p[j]))) { H.slots[k] = d; H.pend.push(f); } } };
});
vi.mock('../board/ui', () => ({ BLUE: '', Row: () => null, Card: () => null, usePick: () => ({ pick: { coin: H.coin } }) }));
import { Manual } from '../board/manual';
const D = (coins: string[]) => ({ start: 1000, coins, min_usd: {}, engine: { state: 'running', fault: null, stale: false, block: null, no_px_s: null }, cash: 1000, realized: 0, positions: [], requests: [], trades: [] });
const find = (n: any): any => (!n || typeof n !== 'object' ? null : Array.isArray(n) ? n.map(find).find(Boolean) : n.type === 'select' ? n : find(n.props?.children));
const draw = (coins: string[]) => {
  const el = (Manual() as any).props.children(D(coins)); let out: any;
  for (let n = 0; n < 3; n++) { H.i = 0; out = el.type(el.props); H.pend.splice(0).forEach(f => f()); }
  return find(out).props;
};
const reset = (c: string) => { H.slots = []; H.pend = []; H.coin = c; };
it('Control L4: picking a symbol that cannot be ordered keeps the form as is, coming back follows again', () => {
  reset('SOL'); const l = ['BTC', 'ETH', 'SOL'];
  expect(draw(l).value).toBe('SOL'); H.coin = 'ETH'; expect(draw(l).value).toBe('ETH');
  H.coin = 'DIA'; expect(draw(l).value).toBe('ETH'); H.coin = 'SOL'; expect(draw(l).value).toBe('SOL');
});
// Screen batch 17: an open-position row states the P&L if its stop is hit (calculation test = ui_next17)
it('N17: P&L if hit on the open-position row', () => {
  const d = { ...D(['BTC']), positions: [{ id: 'p', symbol: 'BTC', side: 'short', entry_price: 100, stop: 110, size_usd: 50, unrealized_usd: null }] };
  const el = (Manual() as any).props.children(d); reset('BTC'); H.i = 0; const out = el.type(el.props);
  const text = (n: any): string => (n == null || typeof n === 'boolean' ? '' : Array.isArray(n) ? n.map(text).join('') : typeof n === 'object' ? text(n.props?.children) : String(n));
  expect(text(out)).toContain('Stop 110.00 (−$5.00 if hit)');
});
// M102 ① review 1 item 7: while the second program monitors in its place, closing works and only new orders are blocked
it('M102: while monitoring in its place only closing works', () => {
  const pos = [{ id: 'p', symbol: 'BTC', side: 'short', entry_price: 100, stop: 110, size_usd: 50, unrealized_usd: null }];
  const off = (state: string) => {
    const d = { ...D(['BTC']), positions: pos, engine: { ...D([]).engine, state, block: 'The trading program has stopped' } };
    const el = (Manual() as any).props.children(d); reset('BTC'); H.i = 0; const out = el.type(el.props), btn: Record<string, boolean> = {};
    const walk = (n: any): void => { if (Array.isArray(n)) n.forEach(walk); else if (n && typeof n === 'object') { if (n.type === 'button') btn[String(n.props.children)] = !!n.props.disabled; walk(n.props?.children); } };
    walk(out); return [btn['Close'], btn['Order']];
  };
  expect([off('covering'), off('waiting for quotes')]).toEqual([[false, true], [true, true]]);
});
