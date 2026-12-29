// the data one decision saw: a missing value is said in words, not 0 or blank; indicators the model did not see are said as not seen.
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, expect, it, vi } from 'vitest';
import { getSeen, NotFound, type Seen, type SeenFrame, type SeenInd } from '../api';
import { factRows, indRows, nextCell, seenBars, seenRange } from '../lib/judge';
import JudgeSeen from './JudgeSeen';
import JudgeViz from './JudgeViz';

afterEach(() => { vi.unstubAllGlobals(); });
const CY = '2026-12-27T12:02:00+00:00', H4 = 14_400;
const none: SeenInd = { rsi: null, macd_hist: null, atr_pct: null, ema20_pct: null, ema50_pct: null, supertrend: null };
const f: SeenFrame = { tf: '4h', bars: [[0, 1, 2, 0.5, 1.5], [H4, 1.5, 3, 1, 2.5]], ind: { ...none, rsi: 0, ema20_pct: -1.234, supertrend: 'down' } };
const seen: Seen = { coin: 'BTC', shown: true, asof: CY, failure: null, also: [], frames: [f, { tf: '1d', bars: [], error: 'no bars received in this cycle' }], decision: { direction: 'short', mode: 'revert', confidence: 2, reason: 'reason text' },
  news: [{ source: 'a.com', title: '<b>Headline</b>', published: '2026-12-27T01:00:00+00:00' }], missing: [['rss:x', '<HTTPError 429>']], funding: 0.00000401, oi: 118850.289, long_short: null, fear_greed: { value: 16, label: 'Extreme Fear' } };
const draw = (v: Seen | Error, us = false) => {
  const qc = new QueryClient({ defaultOptions: { queries: { enabled: false, retryOnMount: false } } }), k = ['seen', 'live_judge', CY, 'BTC'];
  if (v instanceof Error) qc.getQueryCache().build(qc, { queryKey: k }).setState({ status: 'error', error: v }); else qc.setQueryData(k, v);
  return renderToStaticMarkup(<QueryClientProvider client={qc}><JudgeSeen book="live_judge" cycle={CY} coin="BTC" us={us} onClose={() => {}} /></QueryClientProvider>);
};

it('the data of that cycle as it was: decision, reason, numbers, news, sources not received', () => {
  const h = draw(seen);
  for (const w of ['BTC · 12-27 21h data the model saw when deciding', 'short', 'reversion · confidence 2', 'reason text', '12/27 21:02 KST', 'not current quotes', '0.000401%', '118,850 BTC', '16 · Extreme Fear', '1 news headlines', '&lt;b&gt;Headline', 'a.com · 12/27 10:00', 'rss:x', 'HTTPError 429']) expect(h).toContain(w);
  expect(h).toContain('aria-label="2 4-hour bars, from 01-01 09h to 01-01 13h. Last close 2.5. Arrow = the bar right before the decision"');
  expect(h).toContain('daily bars unreadable — no bars received in this cycle'); expect(h.match(/jmini/g)).toHaveLength(1);
  expect(h.match(/not shown to the model/g)).toHaveLength(1); expect(h).toContain('role="region"'); expect(h).toContain('<form method="dialog"');
});
it('a missing value is said to be missing', () => {
  const h = draw({ ...seen, asof: null, decision: null, failure: 'schema', news: null, missing: null, also: ['holdings held then'], frames: [{ ...f, ind: undefined, ind_error: 'gap between bars' }] });
  for (const w of ['No decision for this symbol in this cycle — schema', 'Data as of unknown', 'News headlines unreadable', 'List of sources not received unreadable', 'Indicators unreadable — gap between bars', 'holdings held then']) expect(h).toContain(w);
  expect(h).not.toContain('not shown to the model');
  expect(draw(new Error('no record of that cycle'))).toContain('Data seen then unreadable — no record of that cycle');
});
it('the data of a cycle in which the model was not called is not said to be seen', () => {
  const h = draw({ ...seen, shown: false });
  expect(h).toContain('not sent to the model'); expect(h).not.toContain('data the model saw'); expect(h).not.toContain('seen alongside'); expect(draw(seen)).toContain('Numbers seen alongside');
  expect(indRows({ ...none, supertrend: 'unset' })[5][1]).toBe('unknown from these bars');
});
it('indicators: null is not enough bars, 0 is 0', () => {
  expect(indRows(none).map(r => r[1])).toEqual(Array(6).fill('not enough bars'));
  expect(indRows(f.ind!).map(r => r[1])).toEqual(['0.0', 'not enough bars', 'not enough bars', '−1.23%', 'not enough bars', 'down']);
  expect(indRows({ rsi: 51.26, macd_hist: -123.456, atr_pct: 1, ema20_pct: 0, ema50_pct: 2, supertrend: 'up' }).map(r => r[1])).toEqual(['51.3', '−123.46', '1.00%', '0.00%', '+2.00%', 'up']);
});
it('numbers: what was not received is none, the US ledger has its own cells', () => {
  expect(factRows({ ...seen, funding: null, oi: null, fear_greed: null }, false).map(r => r[1])).toEqual(['none', 'none', 'none', 'none']);
  expect(factRows({ ...seen, funding: -0.0001, fear_greed: { value: 0, label: null } }, false).map(r => r[1])).toEqual(['−0.01%', '118,850 BTC', 'none', '0']);
  expect(factRows({ ...seen, macro: [['^VIX', 14.8], ['^TNX', null]], next_earnings: null }, true)).toEqual([['Volatility index (VIX)', '14.80'], ['US 10-year yield', 'none'], ['Next earnings report', 'none']]);
});
it('chart: leaves room on the right for the decision text', () => { expect(seenRange(30)).toEqual({ from: -0.5, to: 33.5 }); expect(seenRange(2).to).toBe(3.5); });
it('chart: the bars as received', () => expect(seenBars(f)).toEqual([{ time: 0, open: 1, high: 2, low: 0.5, close: 1.5 }, { time: H4, open: 1.5, high: 3, low: 1, close: 2.5 }]));
it('address: the + of the cycle does not become a space, and a 404 says the server reason', async () => {
  const urls: string[] = [];
  vi.stubGlobal('fetch', async (u: string) => { urls.push(u); return new Response('{"error":"no such symbol"}', { status: 404 }); });
  await expect(getSeen('live_judge', CY, 'BTC')).rejects.toThrow('no such symbol');
  await expect(getSeen('live_judge', CY, 'BTC')).rejects.toBeInstanceOf(NotFound);
  expect(urls[0]).toBe('/api/v2/judge/live_judge?cycle=2026-12-27T12%3A02%3A00%2B00%3A00&coin=BTC');
});
it('decision map: every cell is a button with a readable name, Tab only on the latest cycle', () => {
  const h = renderToStaticMarkup(<JudgeViz book="live_judge" us={false} v={{ bar_tf: '4h', equity: [], cards: [], map: { cycles: ['2026-12-27T08:02:00+00:00', CY], coins: ['BTC'], cells: { BTC: { [CY]: { d: 'flat', c: 2 } } }, marks: { BTC: { [CY]: 'exit' } } } }} />);
  expect(h).toContain('aria-label="BTC 12-27 17h · no decision — data seen then" aria-haspopup="dialog" tabindex="-1"');
  expect(h).toContain('aria-label="BTC 12-27 21h · idle · confidence 2 · exit — data seen then" aria-haspopup="dialog" tabindex="0"');
});
it('decision map: arrows move to the next cell or the same column', () => {
  /* eslint-disable @typescript-eslint/no-explicit-any */
  const row = (n: string): any => { const tr: any = {}; tr.children = [0, 1, 2].map(i => ({ id: n + i, cellIndex: i, parentElement: tr })); tr.children.forEach((c: any, i: number) => { c.previousElementSibling = tr.children[i - 1] ?? null; c.nextElementSibling = tr.children[i + 1] ?? null; }); return tr; };
  const a = row('a'), b = row('b'); a.nextElementSibling = b; b.previousElementSibling = a;
  const go = (c: any, k: string) => (nextCell(c, k) as any)?.id;
  expect(['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown', 'Enter'].map(k => go(a.children[1], k))).toEqual(['a0', 'a2', undefined, 'b1', undefined]);
  expect(go(b.children[1], 'ArrowUp')).toBe('a1'); expect(nextCell(null, 'ArrowLeft')).toBeUndefined();
});
