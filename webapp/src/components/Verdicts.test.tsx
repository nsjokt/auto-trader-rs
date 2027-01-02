import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, expect, it, vi } from 'vitest';
import type { Axis, Verdict } from '../api';
import { setLang } from '../i18n';
import { buildMarkers } from './chartModel';
import VerdictTrades, { asTrade } from './VerdictTrades';
import Verdicts from './Verdicts';

vi.stubGlobal('localStorage', { getItem: () => null, setItem: () => {} });
vi.stubGlobal('document', { documentElement: { lang: '' } });
const axis = (name: string, result: Axis['result']): Axis => ({ name, value: 'no trades', rule: 'yearly return > 0', result });
const one: Verdict = { name: 'some_rule', what: 'buys above a line', set: 'base', venue: 'binance', market: 'spot', target: 'BTC+ETH', tf: '1d', day: '2026-12-31', verdict: 'fail', seen_to: '2025-12-31', tried: 3, file: 'some_rule.x',
  axes: [axis('sample', 'pass'), axis('placebo', 'unknown'), axis('look-ahead', 'fail')] };
const client = () => new QueryClient({ defaultOptions: { queries: { retry: false, retryOnMount: false } } });
const draw = (qc: QueryClient) => renderToStaticMarkup(<QueryClientProvider client={qc}><Verdicts /></QueryClientProvider>);
const of = (verdicts: Verdict[]) => { const qc = client(); qc.setQueryData(['verdicts'], { verdicts }); return draw(qc); };
afterEach(() => setLang('en'));

it('loading, a failed read and an empty list are three different things', async () => {
  const qc = client();
  expect(draw(qc)).toContain('Loading…');
  await qc.fetchQuery({ queryKey: ['verdicts'], queryFn: () => Promise.reject(new Error('503')) }).catch(() => {});      // the failure is what is drawn next
  expect(draw(qc)).toContain('Could not read the list — 503');
  expect(draw(qc)).not.toContain('Nothing has been tested yet');
  expect(of([])).toContain('Nothing has been tested yet');
});
it('what failed comes first, then what could not be told; what passed is folded; no button starts anything', () => {
  const h = of([one]), at = ['Did not pass', '1 of 3 checks passed', 'Does not see the future', 'Better than chance', 'Show the 1 checks it passed', 'Enough trades to judge'].map(x => h.indexOf(x));
  expect(at.every(i => i >= 0), String(at)).toBe(true);
  expect(at).toEqual([...at].sort((a, b) => a - b));
  expect(h).toContain('versions tried for this idea so far: 3');
  expect(h).not.toMatch(/<button|<a /);
});
it('a check that does not decide is shown apart and counted nowhere; a verdict by another set of checks says so', () => {
  const h = of([{ ...one, axes: [axis('sample', 'pass'), { ...axis('placebo', 'fail'), counts: false }], checks: 'mine', in_use: false }]);
  expect(h).toContain('1 of 1 checks passed');
  expect(h).not.toContain('1 failed');
  expect(h.indexOf('Show 1 more checks that do not decide')).toBeLessThan(h.indexOf('Better than chance'));
  expect(h).toContain('By the set of checks &quot;mine&quot;');
  expect(of([{ ...one, checks: 'standard', in_use: true }])).not.toContain('By the set of checks');
});
it('an unreadable file is named and is no verdict; a check this screen does not know keeps its own name', () => {
  const h = of([{ name: 'half', error: 'could not read the verdict file' }, { ...one, axes: [axis('brand new check', 'pass')] }]);
  expect(h).toContain('could not read the verdict file');
  expect(h).toContain('brand new check');
  expect(of([{ name: 'half', error: 'could not read the verdict file' }])).not.toMatch(/Did not pass|Not refuted|Nothing has been tested yet/);
});
it('the numbers about luck stand below the checks, count as none of them, and an old verdict has none', () => {
  const notes = [{ name: 'the best parameter set is luck', value: '37% (3 parameter sets)', rule: 'r' }], h = of([{ ...one, notes }]);
  expect(h.indexOf('Was the best setting only luck')).toBeGreaterThan(h.indexOf('Show the 1 checks it passed'));
  expect(h).toContain('37% (3 parameter sets)');
  expect(h).toContain('1 of 3 checks passed');
  expect(of([one])).not.toContain('For reading only');
  setLang('ko');
  expect(of([{ ...one, notes }])).toContain('37%(설정 3개)');
});
const DAY = 86_400, drawn = { symbol: 'BTC', bars: [[DAY, 1, 2, 1, 2], [2 * DAY, 2, 3, 2, 3], [3 * DAY, 3, 3, 1, 1]] as [number, number, number, number, number][],
  trades: [{ side: 1, opened: 0, closed: DAY, entry: 1, exit: 2, pct: 99.8, reason: 'signal' }, { side: 1, opened: 2 * DAY, closed: 3 * DAY, entry: 3, exit: 2.5, pct: -16.87, reason: 'signal' }] };
const tradesOf = (data: unknown) => { const qc = client(); qc.setQueryData(['verdict trades', 'f'], data); return renderToStaticMarkup(<QueryClientProvider client={qc}><VerdictTrades file="f" tf="1d" /></QueryClientProvider>); };
it('a verdict from before trades were kept says so; a newer one does not', () => {
  expect(of([one])).toContain('No trades were kept with this verdict');
  expect(of([{ ...one, trades: true }])).not.toContain('No trades were kept');
});
it('trades of a verdict: counted, the newest first, called a backtest, one older than the bars cannot be picked; no bars is an error and not an empty chart', () => {
  const h = tradesOf([drawn]);
  for (const x of ['<span>Trades</span>2', '<span>Won</span>1', '50%', 'Backtest, after costs', '1 trades are older than the chart', '1970-01-03 → 1970-01-04']) expect(h).toContain(x);
  expect(h.indexOf('16.9%')).toBeLessThan(h.indexOf('99.8%'));
  expect(h.match(/disabled=""/g)).toHaveLength(1);
  expect(tradesOf([{ ...drawn, bars: [] }])).toContain('Could not read the trades');
  expect(tradesOf([])).toContain('Could not read the trades');
});
it('the mark at the exit is the return, in its colour, when there are no dollars', () => {
  const m = buildMarkers(drawn.trades.slice(1).map(x => asTrade('BTC', x)), [], drawn.bars.map(b => b[0]));
  expect(m.map(x => [x.time, x.text, x.color])).toEqual([[2 * DAY, '', '#26a69a'], [3 * DAY, expect.stringContaining('16.9%'), '#ef5350']]);
});
it('a stock is not called spot', () => expect(of([{ ...one, market: 'equity' }])).toMatch(/> stock ·/));
it('speaks Korean', () => {
  setLang('ko');
  const h = of([one]);
  for (const x of ['통과 못 함', '미래를 미리 보지 않나', '거래 없음', '한 해 수익률']) expect(h).toContain(x);
});
