import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, expect, it, vi } from 'vitest';
import type { Axis, Verdict } from '../api';
import { setLang } from '../i18n';
import Verdicts from './Verdicts';

vi.stubGlobal('localStorage', { getItem: () => null, setItem: () => {} });
vi.stubGlobal('document', { documentElement: { lang: '' } });
const axis = (name: string, result: Axis['result']): Axis => ({ name, value: 'no trades', rule: 'yearly return > 0', result });
const one: Verdict = { name: 'some_rule', what: 'buys above a line', set: 'base', venue: 'binance', market: 'spot', target: 'BTC+ETH', tf: '1d', day: '2026-12-31', verdict: 'fail', seen_to: '2025-12-31', tried: 3,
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
it('a stock is not called spot', () => expect(of([{ ...one, market: 'equity' }])).toMatch(/> stock ·/));
it('speaks Korean', () => {
  setLang('ko');
  const h = of([one]);
  for (const x of ['통과 못 함', '미래를 미리 보지 않나', '거래 없음', '한 해 수익률']) expect(h).toContain(x);
});
