// next screen batch 7 (notation) — the rules set in the low items N-4·N-5·N-6 of the batch 2 review (results/m91_review/ui/qa6/verdict.md) and their seams.
// the reviewer's reproduction tests are the three files ui_qa6_note_*.test.ts(x) (as written, only import paths fixed).
import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, expect, it, vi } from 'vitest';
// @ts-ignore — the chart tools are a plain script outside the build (dashboard/chart_tools.js)
import CTmod from '../../../dashboard/chart_tools.js';
import { fmtPx } from '../chart/model';
import PositionCards from '../components/PositionCards';
import { holdFrom } from '../lib/time';
/* eslint-disable @typescript-eslint/no-explicit-any */
const CT: any = CTmod;
afterEach(() => { vi.useRealTimers(); });

// N-5: one rule for price text — if the chart legend (CT.px) and the side cell and tables (fmtPx) write the same value differently, the user reads different prices.
// the two functions live apart (the chart tools are a script outside the build) → their sameness is pinned by values.
it('N-5 price text has one rule: fmtPx and CT.px give the same text at every size and sign', () => {
  const vals: any[] = [0, -0, null, undefined, NaN, Infinity, -Infinity, '61.51', '', 'x', 99.995, 99.99999, 100, 0.9999995, 0.99999949, 1, 1e-7, 4.5e-7, 1e21];
  for (let e = -9; e <= 9; e++) for (const m of [1, 1.234567891, 2.5, 3.14159265, 7.000001, 9.999999]) for (const s of [1, -1]) vals.push(s * m * 10 ** e);
  const diff = vals.filter(v => fmtPx(v) !== CT.px(v)).map(v => `${String(v)}: fmtPx ${fmtPx(v)} / CT.px ${CT.px(v)}`);
  expect(vals.length).toBe(247); expect(diff).toEqual([]);
});
it('N-5 rule: 100 and up 2 decimals · 1 and up 4 · below 1 six significant digits (the sign does not count toward the digits)', () => {
  expect([71500.126, 1450.04, 61.5099983215332, 1.234567, 0.28567, 0.00234567, 0.00000351].map(fmtPx)).toEqual(['71500.13', '1450.04', '61.51', '1.2346', '0.28567', '0.00234567', '0.00000351']);
  expect([-250.123456, -0.5].map(fmtPx)).toEqual(['-250.12', '-0.5']);
});

// N-6: names of drawn lines and measure text follow the same rule — with a fixed 2 decimals every coin below 1 is 0.00.
it('N-6 the names of horizontal lines and horizontal rays use the same price text as the legend', () => {
  expect(CT.TOOLS.h.name({ price: 0.00234567 })).toBe('─ Horizontal 0.00234567');      // tool names come from dashboard/chart_tools.js
  expect(CT.TOOLS.hr.name({ p: 0.00234567 })).toBe('→ Horizontal ray 0.00234567');
  expect(CT.TOOLS.h.name({ price: '71500.126' })).toBe('─ Horizontal 71500.13');       // a saved drawing may hold the value as text
  expect(CT.TOOLS.hr.name({ p: 61.5 })).toBe('→ Horizontal ray 61.5');
});
// checked by values (batch 7 review F-6 — fixer's note): the source regex caught only the `(+d.p).toFixed(2)` form and missed six forms (double Number, array value, digits variable, toPrecision, Math.round, toLocaleString).
// rule = for any tool whose name follows the price, two prices differing only in the sixth significant digit must give different names (prices are not shortened). Risk/reward (pos) is a ratio, not a price, so it is left out.
// the measure text is checked by the two N-6 tests of ui_qa11_lwc through the real click handling of chart_view.js.
it('N-6 no tool shortens a price it puts in its name', () => {
  const d = (v: number) => ({ price: v, p: v, p1: v, p2: v, p3: v, t: 1, t1: 1, t2: 2, text: 'x', kind: 'trend' });
  const keys = Object.keys(CT.TOOLS).filter(k => k !== 'pos');
  expect(keys.length).toBeGreaterThan(5);
  for (const k of keys) {
    const nm = (v: number) => CT.TOOLS[k].name(d(v), 0);
    if (nm(0.00234567) !== nm(123.456)) expect([k, nm(0.00234567) !== nm(0.00234568)]).toEqual([k, true]);
  }
});

// N-4: holding time of an entry known only by date (stocks — the server appends 00:00 of that day). Writing '27 h' without knowing the time claims precision that is not there.
it('N-4 entry known only by date: same day under a day, then the number of days passed', () => {
  const H = 3600, D = 86400;
  expect([0, 23 * H, D - 1].map(n => holdFrom(0, n, true))).toEqual(['same day', 'same day', 'same day']);
  expect([D, 27 * H, 2 * D - 1, 2 * D, 30 * D + 5 * H].map(n => holdFrom(0, n, true))).toEqual(['day 1', 'day 1', 'day 1', 'day 2', 'day 30']);
  expect(holdFrom(5 * D, 0, true)).toBe('same day');                                   // no negative even if a skewed clock puts the entry in the future
});
it('N-4 control: an entry known to the time (coins) stays as before — hours up to 48, days after', () => {
  expect([holdFrom(0, 27 * 3600), holdFrom(0, 48 * 3600 - 1), holdFrom(0, 48 * 3600), holdFrom(0, 27 * 3600, false)]).toEqual(['27 h', '47 h', 'day 2', '27 h']);
});
it('N-4 holding card on the engine screen: stock engines show only the date and days, coin engines the time and hours as before', () => {
  vi.useFakeTimers(); vi.setSystemTime(Date.UTC(2026, 11, 24, 3, 1));
  const p: any = { position_id: 'a', symbol: 'XLE', side: 'long', size_usd: 100, opened_at: '2026-12-23T00:00:00Z', entry_price: 50, last_price: 51, unrealized_pct: 2, unrealized_usd: 2, sl_price: null, tp_price: null };
  const card = (dateOnly: boolean) => renderToStaticMarkup(<PositionCards positions={[p]} hedge={false} dateOnly={dateOnly} onPick={() => {}} />);
  expect(card(true)).toContain('Entry 12/23 · day 1'); expect(card(true)).not.toMatch(/\d+ h\b/);
  expect(card(false)).toContain('Entry 12/23 09:00 · 27 h');
});
