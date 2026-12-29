// N-1: the US stock LLM ledger (live_judge_us) knows only the session date of entries and exits (entry_ms = 00:00 UTC that day, book_us.py) — the engine screen table added 09:00
import { renderToStaticMarkup } from 'react-dom/server';
import { MemoryRouter } from 'react-router-dom';
import { expect, it } from 'vitest';
import JudgePanel from '../components/JudgePanel';
import { holdText } from '../lib/time';
const j = (viz: boolean): any => ({ open: [{ coin: 'NVDA', side: 'long', mode: 'trend', confidence: 3, entry_at: '2026-12-22T00:00:00+00:00', entry_px: 180, reason: 'r' }],
  exits: [{ coin: 'SPY', side: 'long', mode: 'trend', entry_at: '2026-12-01T00:00:00+00:00', exit_at: '2026-12-04T00:00:00+00:00', exit_reason: 'tp', pnl_usd: 3, reason: 'r' }],
  last: { cycle: '2026-12-23', status: 'ok', llm: 'x', decisions: {}, failures: {} }, n90: 1, pnl90: 3, winrate90: 1, fresh: true, chart: { strat: 'stocks', coin: 'NVDA', ex: 'equity' }, pending: null, viz });
const html = (us: boolean) => renderToStaticMarkup(<MemoryRouter><JudgePanel j={j(false)} us={us} book="x" /></MemoryRouter>);
it('N-1 recent exits table: no 09:00 added to a date of the US stock ledger that never had one', () => {
  const h = html(true); expect(h).toContain('12/01'); expect(h).toContain('12/04'); expect(h.match(/12\/0[14] 09:00/g) ?? []).toEqual([]);
});
it('N-1 holding row (when there is no chart data): same rule', () => { expect(html(true)).not.toContain('12/22 09:00'); });
it('control: the coin ledger keeps the time as it is', () => { expect(html(false)).toContain('12/01 09:00'); });
