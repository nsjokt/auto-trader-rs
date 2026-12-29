import { describe, expect, it } from 'vitest';
import { pnlClass, pnlText } from './format';

describe('format', () => {
  it('null gives —', () => expect(pnlText(null, null)).toBe('—'));
  it('loss text', () => expect(pnlText(-0.5, -1)).toContain('loss'));
  it('gain text', () => expect(pnlText(1.234, 4.56)).toBe('gain +1.23% (+$4.56)'));
  it('class', () => {
    expect(pnlClass(1)).toBe('up');
    expect(pnlClass(-1)).toBe('down');
    expect(pnlClass(0)).toBe('flat');
    expect(pnlClass(null)).toBe('flat');
  });
});

import { fmtPrice, usdPct } from './format';
describe('amount + %', () => {
  it('both', () => expect(usdPct(9.68, 7.8)).toBe('+$9.68 (+7.80%)'));
  it('no %', () => expect(usdPct(-1, null)).toBe('−$1.00'));
  it('no amount', () => expect(usdPct(null, null)).toBe('—'));
});
describe('short price ticks', () => {
  it('4 significant digits, trailing zeros dropped', () => {
    expect(fmtPrice(0.140000)).toBe('0.14');
    expect(fmtPrice(0.00901563)).toBe('0.009016');
    expect(fmtPrice(60.4642)).toBe('60.46');
    expect(fmtPrice(1529.44)).toBe('1529.44');
    expect(fmtPrice(98765.4)).toBe('98765.4');
  });
});
