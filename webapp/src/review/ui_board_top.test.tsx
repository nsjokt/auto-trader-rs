// Board top line: when time passes and the query result stays the same, it must redraw itself and say it is old
import { afterEach, expect, it, vi } from 'vitest';
const H = vi.hoisted(() => ({ i: 0, cells: [] as any[], fx: [] as any[], dirty: false, top: null as any }));
vi.mock('react', async orig => {
  const R = await orig<any>();
  const useState = (v: any) => { const k = H.i++; if (!(k in H.cells)) H.cells[k] = typeof v === 'function' ? v() : v;
    return [H.cells[k], (x: any) => { H.cells[k] = typeof x === 'function' ? x(H.cells[k]) : x; H.dirty = true; }]; };
  const useEffect = (f: any) => { const k = H.i++; if (!(k in H.cells)) { H.cells[k] = true; H.fx.push(f); } };      // only the effects of the first draw, once
  return { ...R, default: R, useState, useEffect };
});
vi.mock('../board/ui', async orig => ({ ...(await orig<any>()),
  usePanel: (name: string) => (name === 'top' ? H.top : { data: name === 'safety' ? { items: [] } : undefined, isError: false, error: null }),
  usePick: () => ({ pick: { hidden: [] }, set() {}, uni: undefined }) }));
import BoardPage from '../pages/BoardPage';
afterEach(() => { vi.useRealTimers(); });
const txt = (n: any): string => (n == null || typeof n === 'boolean' ? '' : typeof n !== 'object' ? String(n) : Array.isArray(n) ? n.map(txt).join('') : typeof n.type === 'function' ? '' : txt(n.props?.children));
it('after 5 minutes without an answer the top line does not say all is OK', () => {
  vi.useFakeTimers(); vi.setSystemTime(Date.UTC(2026, 11, 27));
  H.top = { isError: false, error: null, data: { engines: 9, bad: [], coin_usd: 1000, equity_usd: 1000, open_coin: 0, open_equity: 0, blocked_24h: 0, unknown_orders: [], trading: { trading_state: 'ACTIVE' }, at: new Date().toISOString() } };
  const Board = (BoardPage() as any).props.children.type;      // <PickProvider><Board /></PickProvider>
  const draw = () => { H.i = 0; return txt(Board({})); };
  expect(draw()).toContain('Running normally'); H.fx.splice(0).forEach(f => f()); H.dirty = false;
  vi.advanceTimersByTime(5 * 60_000);                          // the query result (H.top) stays — no new answer and no error
  expect(H.dirty).toBe(true);
  const h = draw(); expect(h).toContain('Screen frozen'); expect(h).not.toContain('Running normally');
});
