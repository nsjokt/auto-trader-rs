// Reviewer tests from screen review round 4 (2026-12-25) folded in — verdict results/m91_review/ui/qa4/verdict.md.
// Kept on = control L5 and B1 fixed this time. it.skip = lows not fixed yet (B2~B5) — the batch that fixes them removes the skip.
// useQuery is faked: the result is exactly what a real QueryObserver produced (including the previous symbol's placeholder).
import { QueryClient, QueryClientProvider, QueryObserver, keepPreviousData } from '@tanstack/react-query';
import { renderToStaticMarkup } from 'react-dom/server';
import { beforeEach, expect, it, vi } from 'vitest';
const Q = vi.hoisted(() => ({ map: null as null | Record<string, any> }));
vi.mock('@tanstack/react-query', async orig => {
  const R = await orig<any>();
  return { ...R, useQuery: (o: any, c: any) => (Q.map ? Q.map[o.queryKey[1]] : R.useQuery(o, c)) };
});
import { Card, PickProvider } from '../board/ui';
import { Chart, Sessions } from '../board/panels';
import EngineChart from '../components/EngineChart';
import ConfirmBox from '../components/ConfirmBox';
import TradeTable from '../components/TradeTable';
import PositionCards from '../components/PositionCards';
import enginePageSrc from '../pages/EnginePage.tsx?raw';
import { store } from '../lib/storage';

const boom = () => Promise.reject(new Error('503')), never = () => new Promise<any>(() => {});
beforeEach(() => { Q.map = null; vi.stubGlobal('localStorage', { getItem: () => null, setItem: () => {} }); });
const candles = (coin: string, venue: string) => ({ coin, venue, tf: '2h', candles: [{ t: 1_796_083_200, o: 1, h: 1, l: 1, c: 1, v: 1 }] });
/** An observer that got the previous symbol's value switches to a new symbol, fails, then refetches */
async function deadResult(prev: any, own?: any) {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const o = new QueryObserver<any>(qc, { queryKey: ['p', 'A'], queryFn: async () => prev, placeholderData: keepPreviousData });
  const off = o.subscribe(() => {}); await vi.waitFor(() => expect(o.getCurrentResult().isSuccess).toBe(true));
  o.setOptions({ queryKey: ['p', 'B'], queryFn: boom, placeholderData: keepPreviousData });
  expect(o.getCurrentResult()).toMatchObject({ isPlaceholderData: true, errorUpdateCount: 0 });
  await vi.waitFor(() => expect(o.getCurrentResult().isError).toBe(true));
  const err = o.getCurrentResult();
  o.setOptions({ queryKey: ['p', 'B'], queryFn: own ? async () => own : never, placeholderData: keepPreviousData }); void o.refetch();
  const dead = o.getCurrentResult();
  if (own) await vi.waitFor(() => expect(o.getCurrentResult().isSuccess && !o.getCurrentResult().isPlaceholderData).toBe(true));
  const last = o.getCurrentResult(); off(); return { err, dead, last };
}
const ok = (data: any) => ({ data, isPlaceholderData: false, isError: false, error: null, errorUpdateCount: 0, dataUpdatedAt: Date.now() });
const fail = { data: undefined, isPlaceholderData: false, isError: true, error: new Error('503'), errorUpdateCount: 1, dataUpdatedAt: 0 };
const uni = { coins: ['ETH', 'SOL'], okx: ['SOL'], tfs: ['2h'], watch: [], heat: [] };
const chart = (c: any, b: any) => { Q.map = { universe: ok(uni), candles: c, marks: ok({ coin: 'SOL', trades: [], positions: [] }), book: b }; return renderToStaticMarkup(<PickProvider><Chart /></PickProvider>); };

it('Control L5: Card — still an error while refetching with the previous symbol value left, cleared once received', async () => {
  const r = await deadResult({ v: 'PREV' }, { v: 'OWN' }), draw = (x: any) => { Q.map = { x }; return renderToStaticMarkup(<Card<any> w={1} k="" title="t" panel="x">{d => d.v}</Card>); };
  expect(r.dead).toMatchObject({ isPlaceholderData: true, errorUpdateCount: 1 });
  expect(draw(r.err)).toContain('Could not load: 503');
  expect(draw(r.dead)).toContain('retrying'); expect(draw(r.dead)).not.toContain('PREV');
  expect(draw(r.last)).toContain('OWN'); expect(draw(r.last)).not.toContain('Could not load');
});
it('B1: order book also fails on a symbol whose bars never arrived — while refetching it does not say "the last bar is also a value fetched every 15 seconds"', async () => {
  const { dead } = await deadResult(candles('ETH', 'BINANCE'));
  const h = chart(dead, fail);
  expect(h).not.toContain('the last bar is also a value fetched every 15 seconds'); expect(h).toContain('bars not arriving either');      // the assertion stayed green even with the whole sentence removed (round 5 T-1)
});
it('B1: the failure moment of the same state — with no bars received it does not say "the last value received"', () => {
  const h = chart(fail, fail);
  expect(h).not.toContain('the last bar is the last value received'); expect(h).toContain('bars not arriving either');
});
it('B2: while bars are not arriving the title row does not show the previous symbol exchange name', async () => {
  const { dead } = await deadResult(candles('ETH', 'BINANCE'));
  const h = chart(dead, ok({ coin: 'SOL', venue: 'OKX', bids: [[1, 1]], asks: [[2, 1]] }));
  expect(h.slice(0, h.indexOf('</h2>'))).not.toContain('Binance');
});
it('B3: Engine screen chart — the reason stays while refetching after bars failed', async () => {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } }), queryKey = ['candles', 'e', 'SOL'];
  await qc.fetchQuery({ queryKey, queryFn: boom }).catch(() => {}); void qc.fetchQuery({ queryKey, queryFn: never });
  expect(renderToStaticMarkup(<QueryClientProvider client={qc}><EngineChart engine="e" symbol="SOL" trades={[]} positions={[]} selected={null} /></QueryClientProvider>)).toMatch(/Could not load/);
});
it('B4: trading sessions panel — says so when the bar data cannot be fetched', () => {
  Q.map = { hours: fail };
  expect(renderToStaticMarkup(<Sessions />)).toMatch(/could not be loaded|Could not read|Could not load/);
});
it('B5: the pause confirm dialog opens in a browser with blocked storage', () => {
  vi.stubGlobal('localStorage', { getItem: () => { throw new Error('SecurityError'); }, setItem: () => { throw new Error('SecurityError'); } });
  expect(renderToStaticMarkup(<QueryClientProvider client={new QueryClient()}><ConfirmBox engine="e" act="pause" onClose={() => {}} /></QueryClientProvider>)).toContain('Pause');
});
it('Sibling of P-2: Engine screen holding card — no made-up time (09:00) on a stock entry date, coins keep their time', () => {
  const p: any = { position_id: 'e:XLE', symbol: 'XLE', side: 'long', size_usd: 100, opened_at: '2026-12-01T00:00:00Z', entry_price: 50, last_price: 51, unrealized_pct: 2, unrealized_usd: 2, sl_price: null, tp_price: null };
  const eq = renderToStaticMarkup(<PositionCards positions={[p]} hedge={false} dateOnly onPick={() => {}} />);
  expect(eq).toContain('Entry 12/01 · '); expect(eq).not.toContain('09:00'); expect(eq).not.toContain('(UTC)');
  expect(renderToStaticMarkup(<PositionCards positions={[p]} hedge={false} onPick={() => {}} />)).toContain('Entry 12/01 09:00 · ');
});
it('Engine screen wiring (source): a stock engine passes date-only to the holding cards, and the exchange value is shown as a word', () => {
  expect(enginePageSrc).toContain("dateOnly={d.exchange === 'equity'}");
  expect(enginePageSrc).toContain('`${ko(d.exchange)} ${d.tf}`');
});
it('Sibling of C-06: Engine screen trade table — no made-up time (09:00) on a stock order date, finished trades keep their time', () => {
  const order: any = { symbol: 'XLE', side: 'long', opened_at: '2026-12-01T00:00:00Z', closed_at: '2026-12-01T00:00:00Z', entry_price: 50, exit_price: null, pnl_usd: null, pnl_pct: null, reason: 'rebalance' };
  const html = renderToStaticMarkup(<TradeTable trades={[order]} selected={null} onSelect={() => {}} />);
  expect(html).toContain('>12/01<'); expect(html).not.toContain('09:00'); expect(html).not.toContain('(UTC)');
  const done: any = { ...order, side: 'long', opened_at: '2026-12-01T03:00:00Z', closed_at: '2026-12-02T05:30:00Z', exit_price: 51, pnl_usd: 1, pnl_pct: 2, reason: 'tp' };
  const h2 = renderToStaticMarkup(<TradeTable trades={[done]} selected={null} onSelect={() => {}} />);
  expect(h2).toContain('12/01 12:00'); expect(h2).toContain('12/02 14:30');
});
// ── Batch 12: browser with blocked storage — if screen code uses localStorage directly, that screen or button dies on the exception (root of B5) ──
const rawSrc = import.meta.glob('../**/*.{ts,tsx}', { query: '?raw', import: 'default', eager: true }) as Record<string, string>;
it('Root of B5: screen code uses localStorage only through lib/storage', () => {
  const files = Object.entries(rawSrc).filter(([f]) => !f.includes('.test.') && !f.endsWith('lib/storage.ts')); expect(files.length).toBeGreaterThan(20);
  expect(files.filter(([, s]) => /localStorage/.test(s)).map(([f]) => f)).toEqual([]);
});
it('lib/storage: does not throw on blocked storage, and saves as is on working storage', () => {
  const boom = () => { throw new Error('SecurityError'); }; vi.stubGlobal('localStorage', { getItem: boom, setItem: boom, removeItem: boom });
  expect(store.getItem('a')).toBeNull(); expect(() => { store.setItem('a', '1'); store.removeItem('a'); }).not.toThrow();
  const m = new Map<string, string>(); vi.stubGlobal('localStorage', { getItem: (k: string) => m.get(k) ?? null, setItem: (k: string, v: string) => m.set(k, v), removeItem: (k: string) => m.delete(k) });
  store.setItem('a', '1'); expect(store.getItem('a')).toBe('1'); store.removeItem('a'); expect(store.getItem('a')).toBeNull();
});
it('trade rows and holding cards are reachable by keyboard', () => {
  const t = { opened_at: '2026-12-20T00:00:00Z', closed_at: '2026-12-21T00:00:00Z', symbol: 'ETH', side: 'long', size_usd: 100, pnl_usd: 1, pnl_pct: 1, entry_price: 1, exit_price: 2, reason: 'tp' } as any;
  const p = { position_id: 'p', symbol: 'ETH', side: 'long', size_usd: 100, opened_at: '2026-12-20T00:00:00Z', entry_price: 1, sl_price: null, tp_price: null, last_price: 1, unrealized_pct: 0, unrealized_usd: 0 } as any;
  expect(renderToStaticMarkup(<TradeTable trades={[t]} selected={null} onSelect={() => {}} />)).toMatch(/<tr[^>]*tabindex="0"/);
  expect(renderToStaticMarkup(<PositionCards positions={[p]} hedge={false} onPick={() => {}} />)).toMatch(/class="panel card"[^>]*tabindex="0"|<button[^>]*class="panel card"/);
});
