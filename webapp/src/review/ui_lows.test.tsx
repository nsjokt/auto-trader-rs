// Screen low-defect batch (2026-12-25) — tests written while fixing the lows L1~L7·L9·L10 of review 2 and the older O2·O3.
// Components are drawn with react-dom/server (effects do not run) — behaviour inside hooks is checked by source checks + scripts/app_chart_check.py (browser).
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { renderToStaticMarkup } from 'react-dom/server';
import { beforeEach, expect, it, vi } from 'vitest';
import manualSrc from '../board/manual.tsx?raw';
import panelsSrc from '../board/panels.tsx?raw';
import libSrc from '../board/lib.ts?raw';
import { Card, neverGot, PickProvider, usePick } from '../board/ui';
import uiSrc from '../board/ui.tsx?raw';
import { normTrade, srView } from '../chart/extras';
import { isBotOrder, orderWord } from '../chart/model';
import extrasSrc from '../chart/useExtras.tsx?raw';
import { DetailView } from '../components/BacktestPanel';
import { liveBar, liveFrom } from '../components/chartModel';
import engineChartSrc from '../components/EngineChart.tsx?raw';
import StatsBar from '../components/StatsBar';
import chartPageSrc from '../pages/ChartPage.tsx?raw';
import enginePageSrc from '../pages/EnginePage.tsx?raw';

beforeEach(() => { vi.stubGlobal('localStorage', { getItem: () => null, setItem: () => {} }); });
const boom = () => Promise.reject(new Error('503'));

it('L1: a late backtest failure goes through the same checks as the success path — it does not stay in another symbol side panel', () => {
  expect(extrasSrc).toContain("}).catch(e => { if (n === srReq.current && k === keyRef.current && s === c.sel.current && srRef.current === 'backtest') srFail(tr('Backtest failed: {why}', { why: e.message })); });");      // batch 12 (F8): the request number too — a late failure after switching off and on
});
it('L2: if the symbol list has not arrived yet, retry in 10 seconds (5 minutes once received)', () => {
  expect(uiSrc).toContain("queryKey: ['board', 'universe'], queryFn: () => getPanel<Universe>('universe'), refetchInterval: q => (q.state.data ? 300_000 : 10_000)");
});
it('L3: the Board opens even in a browser with blocked storage (localStorage) — with defaults', () => {
  vi.stubGlobal('localStorage', { getItem: () => { throw new Error('SecurityError'); }, setItem: () => { throw new Error('SecurityError'); } });
  const Probe = () => <i>{usePick().pick.coin}|{usePick().pick.tf}</i>;
  const html = renderToStaticMarkup(<QueryClientProvider client={new QueryClient()}><PickProvider><Probe /></PickProvider></QueryClientProvider>);
  expect(html).toMatch(/<i>[A-Z]+\|\w+<\/i>/);
});
it('L4: picking a symbol that cannot be ordered keeps the order form symbol (it does not switch to the first in the list)', () => {
  expect(manualSrc).toContain('useEffect(() => { if (d.coins.includes(focus)) setCoin(focus); }, [focus]);');
});
it('L5: a panel that failed without ever receiving data for the current choice stays an error while refetching', async () => {
  expect(neverGot({ errorUpdateCount: 1, data: undefined, isPlaceholderData: false })).toBe(true);
  expect(neverGot({ errorUpdateCount: 2, data: { old: 1 }, isPlaceholderData: true })).toBe(true);      // what is shown is the previous symbol value
  expect(neverGot({ errorUpdateCount: 1, data: { own: 1 }, isPlaceholderData: false })).toBe(false);     // received afterwards (the failure count does not go back to 0)
  expect(neverGot({ errorUpdateCount: 0, data: undefined, isPlaceholderData: false })).toBe(false);      // first fetch in progress
  expect(neverGot({ errorUpdateCount: 1, data: null, isPlaceholderData: false })).toBe(false);           // null is a received value too
  const draw = async (failedBefore: boolean) => {
    const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } }), queryKey = ['board', 'x', { coin: 'SOL' }];
    if (failedBefore) await qc.fetchQuery({ queryKey, queryFn: boom }).catch(() => {});
    void qc.fetchQuery({ queryKey, queryFn: () => new Promise(() => {}) });      // refetching (never finishes)
    return renderToStaticMarkup(<QueryClientProvider client={qc}><Card<{ v: number }> w={3} k="#fff" title="Panel" panel="x" q={{ coin: 'SOL' }}>{d => <b>{d.v}</b>}</Card></QueryClientProvider>);
  };
  expect(await draw(true)).toContain('Could not load — retrying');
  expect(await draw(true)).not.toContain('Loading…');
  expect(await draw(false)).toContain('Loading…');
  // the case where the previous symbol value remains (placeholder) cannot be built with a one-shot render — checked in the source
  expect(uiSrc).toContain('{r.data && !dead ? children(r.data) :');
  expect(uiSrc).toContain("className={`c${r.isPlaceholderData && !dead ? ' wait' : ''}`}");
  expect(panelsSrc).toContain('const cDead = neverGot(c);');      // the chart panel bars use the same rule (a panel that does not use Card)
  expect(panelsSrc).toContain('{c.data && !cDead ? <CandleChart');
  expect(panelsSrc).toContain('(b.isError || neverGot(b))');
});
it('L6: Enter·Space pressed on the ✕ button inside a row do not select that row', () => {
  expect(libSrc).toContain("if (e.target === e.currentTarget && (e.key === 'Enter' || e.key === ' ')) { e.preventDefault(); f(); }");
});
it("L7: the 'why not buying' link only on running strategies", () => {
  expect(chartPageSrc).toContain(`{mode === 'strategy' && meta.operating !== false ? <Link to="/" className="muted"`);
});
it('L9: after the bar rolls over and until the server sends the new bar, the high and low of the bar the screen made carry on', () => {
  const last = { t: 0, o: 10, h: 11, l: 9, c: 10 }, id = 'SOL|1m';
  let made: { id: string; bar: typeof last } | null = null;
  const tick = (px: number, now: number, l = last, i = id) => { const bar = liveBar(liveFrom(l, made, i), px, now, 60); made = { id: i, bar }; return bar; };
  expect(tick(10, 61)).toEqual({ t: 60, o: 10, h: 10, l: 10, c: 10 });       // new bar starts
  expect(tick(12, 62)).toEqual({ t: 60, o: 10, h: 12, l: 10, c: 12 });       // used to be { o: 12, h: 12, l: 12 } — rebuilt every second
  expect(tick(9, 63)).toEqual({ t: 60, o: 10, h: 12, l: 9, c: 9 });
  const server = { t: 60, o: 10.5, h: 12.5, l: 8, c: 9 };                    // the server sent that bar → carry on from the received bar
  expect(tick(9.5, 64, server)).toEqual({ t: 60, o: 10.5, h: 12.5, l: 8, c: 9.5 });
  expect(tick(20, 65, { t: 0, o: 1, h: 1, l: 1, c: 1 }, 'ETH|1m')).toEqual({ t: 60, o: 20, h: 20, l: 20, c: 20 });      // another chart — does not carry on the bar the previous chart made
  expect(liveFrom(last, { id, bar: { ...last, t: -60 } }, id)).toBe(last);    // anything earlier than the received bar is dropped
  expect(engineChartSrc).toContain('const b = liveBar(liveFrom(last, made.current, id), live, Date.now() / 1000, tfSec);');
  expect(engineChartSrc).toContain('made.current = { id, bar: b };');
});
it('L10: the backtest detail says its curve and monthly table are in UTC (the trade list is KST)', () => {
  const html = renderToStaticMarkup(<DetailView d={{ engine: 'e', n: 0, pnl_usd: 0, max_dd_usd: 0, curve: [], monthly: {}, trades: [] }} />);
  expect(html).toContain('Curve dates and table months are in UTC');
});
it("O3: a stock engine P&L is 'Unrealised P&L (excl. interest)', not 'realised'", () => {
  const stats = { n: 3, pnl_usd: 17.4, wins: 0, winrate: null, avg_pnl_usd: null, worst_pnl_usd: null, avg_pct: null, alloc_usd: 5000, pnl_pct: 0.35 };
  expect(renderToStaticMarkup(<StatsBar stats={stats} equity />)).toContain('Unrealised P&amp;L (excl. interest)');
  expect(renderToStaticMarkup(<StatsBar stats={stats} equity />)).not.toContain('Realised P&amp;L');
  expect(renderToStaticMarkup(<StatsBar stats={stats} />)).toContain('Realised P&amp;L');
  expect(enginePageSrc).toContain("<StatsBar stats={d.stats} equity={d.exchange === 'equity'} />");
});
it('O2: an order-only row (stock rebalancing) is not drawn like a finished trade', () => {
  expect(isBotOrder({ pnl_usd: null, closed_at: null, opened_at: '2026-12-01T00:00:00' })).toBe(true);
  expect(isBotOrder({ pnl_usd: 0, closed_at: '2026-12-02T00:00:00' })).toBe(false);       // a finished trade with P&L 0
  expect(isBotOrder({ pnl_usd: null, closed_at: '2026-12-02T00:00:00' })).toBe(false);
  expect(isBotOrder({ pnl_usd: 3, closed_at: null })).toBe(false);                         // a row with P&L is not a single order
  expect([orderWord({ trade_type: 'buy' }), orderWord({ trade_type: 'sell' }), orderWord({ side: 'long' })]).toEqual(['buy', 'sell', 'buy']);      // the server's order rows give only trade_type, no side (measured on the ops answer 12-25)
  const day = (d: number) => `2026-12-0${d}T00:00:00`, sec = (d: number) => Date.UTC(2026, 11, d) / 1000;
  const tr = [normTrade(day(1), day(2), 'long', 5), normTrade(day(3), null, 'sell', null, true), normTrade(day(4), null, 'buy', null, true)];
  expect(tr[0].order).toBeUndefined();
  const v = srView(tr, [], sec(9), { f: sec(1), t: sec(9) });
  expect(v.markers.map(m => m.text)).toEqual(['L', '+5', 'sell', 'buy']);      // an order's sell is not written as 'S' (short)
  expect([v.n, v.orders, v.cum]).toEqual([1, 2, 5]);
  expect(srView(tr, [], sec(3), { f: sec(1), t: sec(9) }).orders).toBe(1);        // only up to the replay cursor
  // screen side (source checks): live-trade overlay·trades tab
  expect(extrasSrc).toContain('...ord.map((t: any) => normTrade(t.opened_at, null, t.side || t.trade_type, null, true))');
  expect(extrasSrc).toContain("c.setStatus(ord.length && !raw.length ? tr('{n} orders (rebalancing — no per-trade P&L)', { n: ord.length }) : tr('{n} live trades', { n: raw.length }))");
  expect(extrasSrc).toContain("srData.current.trades.every(t => t.order) ? <div>{tr('{n} orders · rebalancing, so there is no per-trade P&L', { n: srBox.orders })}</div>");      // batch 12 (F6): even with 0 orders before the cursor — behaviour in ui_qa4_chart F6
  expect(chartPageSrc).toContain('const ordersOnly = trades.length > 0 && trades.every(isBotOrder);');
  expect(chartPageSrc).toContain("{ordersOnly ? tr('Orders {n} · {m} since isolation', { n: trades.length, m: since.length }) :");
  expect(chartPageSrc).toContain("{isBotOrder(t) ? <td className=\"muted\" title={tr('A single order (rebalancing) — no matching exit record or per-trade P&L')}>—</td>");
  expect(chartPageSrc).toContain('<td>{isBotOrder(t) ? orderWord(t) : ko(t.side)}</td>');
  expect(chartPageSrc).toContain("title: isBotOrder(t) ? orderWord(t) : tr('Entry') })");      // the line drawn when an order row is clicked — not labelled 'Entry'
  expect(chartPageSrc).toContain("(t.closed_at || (isBotOrder(t) ? t.opened_at : '') || '') >= '2026-11-21'");
});
