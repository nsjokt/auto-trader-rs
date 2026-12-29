// qa19 screen: board panels and the benchmark line — server answers are given as they are in board.py / report.py
import { renderToStaticMarkup } from 'react-dom/server';
import { MemoryRouter } from 'react-router-dom';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
const Q = vi.hoisted(() => ({ map: {} as Record<string, any> }));
vi.mock('@tanstack/react-query', async orig => ({ ...(await orig<any>()), useQuery: (o: any) => Q.map[o.queryKey[1]] }));
import { Brief, Llm, Safety, Checklist } from '../board/panels';
import { PickProvider } from '../board/ui';
import BacktestPanel from '../components/BacktestPanel';
import BenchLine from '../components/BenchLine';
const ok = (data: any, o: any = {}) => ({ data, isPlaceholderData: false, isError: false, error: null, errorUpdateCount: 0, dataUpdatedAt: Date.now(), ...o });
const raw = (C: () => JSX.Element) => renderToStaticMarkup(<MemoryRouter><PickProvider><C /></PickProvider></MemoryRouter>);
const draw = (C: () => JSX.Element) => raw(C).replace(/<[^>]+>/g, '|').replace(/\|+/g, '|');
const text = (el: JSX.Element) => renderToStaticMarkup(el).replace(/<[^>]+>/g, '');
beforeEach(() => { vi.useFakeTimers(); vi.setSystemTime(Date.UTC(2026, 11, 25, 3)); Q.map = { universe: ok({ coins: ['BTC'], okx: [], tfs: ['2h'], watch: [], heat: [] }) }; vi.stubGlobal('localStorage', { getItem: () => null, setItem: () => {} }); });
afterEach(() => { vi.useRealTimers(); vi.unstubAllGlobals(); });
const brief = (o: object = {}) => ok({ at: '2026-12-25T07:00+09:00', totals: { d1: { pnl: -51.14, n: 1 } }, summary: null, error: null, odd: [], look: [], watch: [], skip: ['a'], ...o });
it('P1 safety: null, missing, odd values are never told as kept; detail null does not break the panel', () => {
  Q.map.safety = ok({ items: [{ text: 'a', ok: null, detail: null }, { text: 'b', detail: 'x' }, { text: 'c', ok: false, detail: 'y' }] }); const h = draw(Safety);
  expect(h).not.toContain('kept'); expect(h.match(/unknown/g)!.length).toBe(2); expect(h).toContain('broken');
});
it('P2 safety: loading, failed, old server and failed refresh are told apart', () => {
  Q.map.safety = ok(undefined, { dataUpdatedAt: 0 }); expect(draw(Safety)).toContain('Loading');
  Q.map.safety = ok(undefined, { isError: true, error: new Error('unknown_panel'), errorUpdateCount: 1, dataUpdatedAt: 0 }); expect(draw(Safety)).toContain('Could not load: unknown_panel');
  Q.map.safety = ok({ items: [{ text: 'a', ok: true, detail: '' }] }, { isError: true, error: new Error('x'), errorUpdateCount: 1 }); expect(draw(Safety)).toContain('Refresh failed, previous value');
});
it('P3 briefing of five days ago (the job stopped): the panel says that it is old, not only its date', () => {
  Q.map.brief = brief(); expect(draw(Brief)).toContain('Written 12/25 07:00'); expect(draw(Brief)).not.toContain('days old'); Q.map.brief = brief({ at: '2026-12-20T07:00+09:00' }); const h = draw(Brief);
  expect(h).toContain('Written 12/20 07:00'); expect(h).toMatch(/days old|hours old|none made since|stopped|stale/);
});
it('P4 no summary and no error (LLM not connected): the panel says there is no summary', () => { Q.map.brief = brief(); expect(draw(Brief)).toMatch(/summary/); });
it('bold marks (**) in the summary are not shown as characters', () => { Q.map.brief = brief({ summary: '**Overall** loss **1 trade**' }); const s = draw(Brief); expect(s).toContain('Overall loss 1 trade'); expect(s).not.toContain('**'); });
const judge = (o: object) => ok({ judges: [{ engine: 'live_judge', n: 3, pnl: 1, open: null, ...o }] });
it('P5 LLM panel: numbers could not be checked = said, not silent', () => { Q.map.llm = judge({ reasons: 5, odd: 0 }); expect(draw(Llm)).toContain('0/5'); Q.map.llm = judge({ reasons: 0, odd: 0 }); expect(draw(Llm)).not.toMatch(/NaN|0\/0/); Q.map.llm = judge({}); expect(draw(Llm)).toMatch(/numbers/); });
it('P6 LLM panel: does not call the count an upper bound of invented numbers (a number that matches by chance counts as found)', () => { Q.map.llm = judge({ reasons: 276, odd: 34 }); expect(raw(Llm)).not.toContain('upper bound'); });
const b = (o: object = {}) => ({ years: 6.3, hold: { total_pct: 1, cagr_pct: 25.2, mdd_pct: -76.6 }, cash: { cagr_pct: 3 }, ...o });
it('P7 bench line: a value that rounds to zero has no sign', () => { expect(text(<BenchLine cagr={-0.04} bench={b()} name="ETH" />)).toContain('strategy 0.0%'); });
it('P8 bench line in the engine panel: hedge = no hold comparison, lost more than the wallet = dash, no NaN', () => {
  const live = { n: 0, avg_pct: null } as any, h = text(<BacktestPanel bt={{ date: 'd', trades: 1, max_dd_usd: -5, cagr_pct: null, bench: b({ hold: null }) }} live={live} />);
  expect(h).toContain('No holding comparison'); expect(h).toContain('strategy —'); expect(h).not.toMatch(/NaN|undefined|null/);
});
it('the backtest cell uses − for negatives too', () => {
  const live = { n: 0, avg_pct: null } as any, h = text(<BacktestPanel bt={{ date: 'd', worst_pct: -12.5, avg_pct: -0.3 }} live={live} />);
  expect(h).toContain('−12.5%'); expect(h).toContain('−0.3%'); expect(h).not.toMatch(/-\d/);
});
it('checklist cell: an unknown condition is a condition left', () => {
  Q.map.checklist = ok({ items: [{ text: 'a', ok: null, detail: 'settlement unreadable' }, { text: 'b', ok: null, detail: 'parity unreadable' }, { text: 'c', ok: true, detail: 'once' }, { text: 'd', ok: false, detail: 'not built' }, { text: 'e', ok: null, detail: 'user' }] });
  const h = draw(Checklist);
  expect(h).not.toContain('conditions left: 1');
  expect(h).toMatch(/conditions left: 4|unknown among them: 3/);                   // 1 of the 5 is kept
});
