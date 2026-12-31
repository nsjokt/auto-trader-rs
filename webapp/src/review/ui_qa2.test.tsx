// Reproduction tests from screen redesign review 2 (2026-12-24) — the reviewer's tests (results/m91_review/ui/qa2/screen) folded in. Components are drawn with react-dom/server (effects do not run).
// Fixer's note: source is read with ?raw instead of node:fs (the screen-side tsc has no node types) · '(fixer)' = assertions and tests added while fixing.
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { renderToStaticMarkup } from 'react-dom/server';
import { MemoryRouter } from 'react-router-dom';
import { beforeEach, expect, it, vi } from 'vitest';
import { Chart } from '../board/panels';
import { PickProvider } from '../board/ui';
import { overlayFor } from '../chart/model';
import extrasSrc from '../chart/useExtras.tsx?raw';
import { buildMarkers, buildTradeLines } from '../components/chartModel';
import TradeTable from '../components/TradeTable';
import chartPageSrc from '../pages/ChartPage.tsx?raw';
import PinePage from '../pages/PinePage';

const T0 = 1_796_083_200;      // bar start (seconds)
const bar = (i: number, c: number) => ({ t: T0 + i * 7200, o: c, h: c, l: c, c, v: 1 });
const UNI = { coins: ['ETH', 'SOL'], okx: ['ETH', 'SOL'], tfs: ['2h'], watch: ['SOL'], heat: ['SOL'] };
const candles = { coin: 'SOL', venue: 'OKX', tf: '2h', candles: [bar(0, 200), bar(1, 190)] };
const marks = { coin: 'SOL', trades: [], positions: [] };
const book = { coin: 'SOL', venue: 'OKX', bids: [[199.5, 1]], asks: [[200.5, 1]] };
const boom = () => Promise.reject(new Error('503'));

beforeEach(() => { vi.stubGlobal('localStorage', { getItem: () => null, setItem: () => {} }); });

/** Puts in the received values (ok), then leaves the fail panels failed on a refetch, and the again panels refetching once more (never finishes). */
async function board(ok: Record<string, unknown>, fail: string[], again: string[] = []) {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const key = (n: string) => n === 'universe' ? ['board', n] : ['board', n, n === 'candles' ? { coin: 'SOL', tf: '2h' } : { coin: 'SOL' }];
  for (const [n, v] of Object.entries(ok)) qc.setQueryData(key(n), v);
  for (const n of fail) await qc.fetchQuery({ queryKey: key(n), queryFn: boom, staleTime: 0 }).catch(() => {});
  for (const n of again) void qc.fetchQuery({ queryKey: key(n), queryFn: () => new Promise(() => {}), staleTime: 0 });
  return renderToStaticMarkup(<QueryClientProvider client={qc}><PickProvider><Chart /></PickProvider></QueryClientProvider>);
}
const headline = (html: string) => /<b class="n">([^<]*)<\/b>/.exec(html)?.[1];

it('Control: with everything received the big number is the order-book mid and there is no failure text', async () => {
  const html = await board({ universe: UNI, candles, marks, book }, []);
  expect(headline(html)).toContain('200');
  expect(html).not.toMatch(/Could not load|Could not read|could not be read|unreadable|[Ff]ailed|not arriving/);
  expect(html).toContain('(0 since 11/21)');      // (fixer) read but empty = says 0
});
it('SCR-3 when trade and holding markers cannot be read the chart says so', async () => {
  const html = await board({ universe: UNI, candles, book }, ['marks']);
  expect(html).toMatch(/Could not load|Could not read|could not be read|unreadable|[Ff]ailed/);
  expect(html).not.toContain('since 11/21');      // (fixer) unreadable is not counted as '0'
});
it('(fixer) the failure text stays while refetching after markers could not be read — a query that failed without data goes back to "loading" on every refetch (text flicker)', async () => {
  expect(await board({ universe: UNI, candles, book }, ['marks'], ['marks'])).toContain('Trade and holding markers unreadable');
});
it('(fixer) when a re-read fails with markers read earlier, it says they are the previous value', async () => {
  expect(await board({ universe: UNI, candles, book, marks }, ['marks'])).toContain('could not be read again (previous value)');
});
it('(fixer) when only the manual order ledger cannot be read it says so (strategy markers stay)', async () => {
  const html = await board({ universe: UNI, candles, book, marks: { ...marks, manual_error: 'database is locked' } }, []);
  expect(html).toContain('Manual order markers unreadable');
  expect(html).toContain('(0 since 11/21)');
});
it('(fixer) the count is written only for markers of the current symbol — what remains right after a symbol change or while a new query fails is the previous symbol value', async () => {
  const html = await board({ universe: UNI, candles, book, marks: { coin: 'ETH', trades: [sell], positions: [] } }, []);
  expect(html).not.toContain('since 11/21');
});
it('SCR-4 when the order book query fails it uses the new bar close (190), not the frozen order-book mid (200)', async () => {
  const html = await board({ universe: UNI, candles, marks, book }, ['book']);
  expect(headline(html)).toContain('190');
  expect(html).toContain('Order book not arriving');      // (fixer) adds that the note's 'every second from the order-book mid' is not true right now
});

const sell: any = { symbol: 'XLE', side: 'short', opened_at: new Date(T0 * 1000).toISOString(), closed_at: new Date(T0 * 1000).toISOString(), entry_price: 90, exit_price: null, pnl_usd: null, pnl_pct: null, reason: 'rebalance' };
it('C-1 the table does not call a stock sell order "not an exit" or short', () => {
  const html = renderToStaticMarkup(<TradeTable trades={[sell]} selected={null} onSelect={() => {}} />);
  expect(html).not.toContain('not an exit');
  expect(html).not.toContain('short');
  expect(html).toContain('sell');      // (fixer)
  expect(renderToStaticMarkup(<TradeTable trades={[{ ...sell, exit_price: 80, pnl_usd: 10 }]} selected={null} onSelect={() => {}} />)).toContain('short');      // (fixer) a trade with P&L stays 'short'
});
it('C-1 chart markers and the selected trade lines do not say short either', () => {
  const words = [...buildMarkers([sell], [], [T0, T0 + 86_400]).map(m => m.text), ...buildTradeLines(sell).map(l => l.title)].join(' ');
  expect(words).not.toContain('short');
  expect(words).toBe('sell sell');      // (fixer)
});
it('SCR-1 when the selection changes the previous symbol trade markers are cleared (source check — the real behaviour is checked in a browser by scripts/app_chart_check.py item 11)', () => {
  const end = chartPageSrc.indexOf('[ready, selKey]);'), effect = chartPageSrc.slice(chartPageSrc.lastIndexOf('useEffect(', end), end);
  expect(effect).toContain('onSelection()');
  expect(effect).toContain('setMarkers([])');
  expect(effect).toMatch(/^\s*V\.current\?\.setMarkers\(\[\]\); setPos\(null\);/m);      // (fixer) holdings are cleared unconditionally too — during the overlay they are not re-read, so the previous symbol holdings stayed (O7)
  expect(extrasSrc).toMatch(/const onSelection = \(\) => \{[^}]*srData\.current = null/);      // (fixer) does not redraw with the previous symbol overlay data (O8)
});
it('Long-standing: the chart screen draws a stock sell as an S (short) arrow', () => {
  const o = overlayFor([], [{ trade_type: 'sell', opened_at: '2026-12-01T00:00:00', closed_at: null, pnl_usd: null } as any], 90, [T0], true);
  expect(o.markers.map(m => m.text)).not.toContain('S');
  expect(o.markers.map(m => [m.shape, m.text])).toEqual([['arrowDown', 'sell']]);      // (fixer)
  const buy = overlayFor([], [{ trade_type: 'buy', opened_at: '2026-12-01T00:00:00', closed_at: null, pnl_usd: null } as any], 90, [T0], true);
  expect(buy.markers.map(m => [m.shape, m.text])).toEqual([['arrowUp', 'buy']]);      // (fixer)
  const done = overlayFor([], [{ side: 'short', trade_type: 'directional', opened_at: '2026-12-01T00:00:00', closed_at: '2026-12-02T00:00:00', pnl_usd: 3 }], 90, [T0], true);
  expect(done.markers.map(m => m.text)).toEqual(['S', '+3']);      // (fixer) closed coin trades stay as they are
});
const pine = (qc: QueryClient) => renderToStaticMarkup(<QueryClientProvider client={qc}><MemoryRouter><PinePage /></MemoryRouter></QueryClientProvider>);
it('Long-standing: an unreadable Pine list is drawn as "No results"', async () => {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  await qc.fetchQuery({ queryKey: ['pine'], queryFn: boom }).catch(() => {});
  const html = pine(qc);
  expect(html).not.toContain('No results');
  expect(html).not.toContain('No watches');      // (fixer) the watch panel from the same list too
  // (fixer) the drawing above is 'loading' (a query that failed without data is retried when the screen mounts) — the text of the ended-in-failure state is checked with retry on mount off
  const still = new QueryClient({ defaultOptions: { queries: { retry: false, retryOnMount: false } } });
  await still.fetchQuery({ queryKey: ['pine'], queryFn: boom }).catch(() => {});
  expect(pine(still)).toContain('Could not read the list — 503');
});
it('(fixer) while the Pine list is loading it is not "No results"·"No watches" either — only when fully read and empty', () => {
  const wait = pine(new QueryClient());
  expect(wait).toContain('Loading');
  expect(wait).not.toMatch(/No results|No watches/);
  const qc = new QueryClient();
  qc.setQueryData(['pine'], { results: [], watch: [], alert_log: [] });
  expect(pine(qc)).not.toMatch(/My Pine strategies|Alert watch/);      // records of tools that are gone: without a record there is nothing to show
  qc.setQueryData(['pine'], { results: [], watch: [], alert_log: [{ at: '2026-12-20T00:00:00+00:00', lines: ['x'] }] });
  expect(pine(qc)).toMatch(/Alert watch/);
});
