import { expect, it } from 'vitest';
// @ts-ignore
import CTmod from '../../../dashboard/chart_tools.js';
import { fmtPx } from '../chart/model';
import { holdFrom, dayOnly } from '../lib/time';
const CT: any = CTmod;
it('N-5 legend (CT.px) and side panel (fmtPx): same text below 0.1 too', () => {
  for (const v of [0.0123456, 0.00234567, 0.00023456, 0.00000351]) expect.soft(fmtPx(v), String(v)).toBe(CT.px(v));
});
it('N-6 horizontal line name in the drawing list: a cheap coin price is not 0.00', () => { expect(CT.TOOLS.h.name({ price: 0.00234567 })).not.toBe('─ Horizontal 0.00'); });
it('control: px edges', () => {
  const t: [any, string][] = [[99.99999, '100'], [0.9999999, '1'], [-0, '0'], [0, '0'], [71500, '71500'], [1450.04, '1450.04'], [152345000, '152345000'], [0.0000123456, '0.0000123456'], [Infinity, '–'], ['61.51', '61.51']];
  for (const [v, s] of t) expect.soft(CT.px(v), String(v)).toBe(s);
  expect.soft(CT.px(4.5e-7)).toBe(String(4.5e-7));      // same exponent notation as the old legend
  expect.soft(CT.px(1.234567)).toBe('1.2346');
});
it('control: holdFrom·dayOnly edges', () => {
  expect([holdFrom(100, 0), holdFrom(0, 48 * 3600 - 1), holdFrom(0, 48 * 3600), holdFrom(NaN, 0)]).toEqual(['0 h', '47 h', 'day 2', 'day NaN']);
  expect(dayOnly('2026-12-01T00:00:00Z')).toBe('12/01');
});
