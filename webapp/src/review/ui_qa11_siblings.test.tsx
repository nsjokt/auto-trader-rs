// Reviewer tests from screen batch 7 review round 1 (2026-12-25, passed) folded in — verdict results/m91_review/ui/qa11/verdict.md. Ran them myself: 14 of 30 red at 5afd8fd (same as the report).
// Enabled = the exponent-notation boundary · text and empty values in saved drawings. F-4 (prices on the engine screen's cards and trade table cut to 6 significant digits) was fixed in batch 9 and its skip removed.
// Fixer's note: dropped the test that read the brief's sentence (F-7) and the seven tests aimed at the old source regex — the sentence was fixed, and the regex tests became tests on values (N-6 in ui_n7_format; the seven forms are mutations M30–M36).
import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it } from 'vitest';
// @ts-ignore
import CTmod from '../../../dashboard/chart_tools.js';
import { fmtPx } from '../chart/model';
import PositionCards from '../components/PositionCards';
import TradeTable from '../components/TradeTable';
const CT: any = CTmod;
const p: any = { position_id: 'a', symbol: 'BTC', side: 'long', size_usd: 100, opened_at: '2026-12-23T03:00:00Z', entry_price: 67123.45, last_price: 67200.12, unrealized_pct: 1, unrealized_usd: 1, sl_price: 61234.56, tp_price: null };
const t: any = { opened_at: '2026-12-23T03:00:00Z', closed_at: '2026-12-24T03:00:00Z', symbol: 'BTC', side: 'long', size_usd: 100, pnl_usd: 1, pnl_pct: 1, entry_price: 67123.45, exit_price: 67200.12, reason: 'tp' };
it('S-1 engine cards: BTC price keeps cents like the chart side panel', () => { const h = renderToStaticMarkup(<PositionCards positions={[p]} hedge={false} onPick={() => {}} />).replace(/,/g, ''); expect(fmtPx(67123.45)).toBe('67123.45'); expect(h).toContain('67123.45'); });
it('S-2 engine trade table: same', () => { expect(renderToStaticMarkup(<TradeTable trades={[t]} selected={null} onSelect={() => {}} />).replace(/,/g, '')).toContain('67123.45'); });
it('exponent only under 1e-6', () => { expect([1e-6, 3.51e-6, 9.99999e-7, 4.5e-7].map(fmtPx)).toEqual(['0.000001', '0.00000351', '9.99999e-7', '4.5e-7']); });
it('saved drawings with string / null / missing / bare values do not throw', () => {
  const L = CT.restoreList({ h: ['0.00234567', 61.5, { price: null }, { price: '71500.126' }], hr: [{ t: 1, p: '0.5' }, { t: 1, p: null }, { t: 1 }], f: [{ p1: '1', p2: null }], pos: [{ entry: '1', stop: null, target: '2' }] });
  const nm = (k: string) => L.filter((x: any) => x.key === k).map((x: any, i: number) => CT.TOOLS[k].name(x.data, i));
  // Korean on purpose: dashboard/chart_tools.js (outside webapp/src) still names its tools in Korean
  expect(nm('h')).toEqual(['─ 수평 0.00234567', '─ 수평 61.5', '─ 수평 –', '─ 수평 71500.13']); expect(nm('hr')).toEqual(['→ 수평 레이 0.5', '→ 수평 레이 –', '→ 수평 레이 –']);
  expect([...nm('f'), ...nm('pos')].every(x => typeof x === 'string')).toBe(true);
});
