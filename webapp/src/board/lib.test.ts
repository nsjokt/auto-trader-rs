import { describe, expect, it } from 'vitest';
import { ageText, blockKo, condValue, cumulate, decimals, ko, orderRoom, price, qty, reasonKo, scale, sg, steps, usSession } from './lib';

describe('Board helpers', () => {
  it('order book decimals come from the values received, quantities fit their size', () => {
    expect(decimals([60.1, 60.11, 60])).toBe(2);
    expect(decimals([0.12345, 0.1234])).toBe(5);
    expect(decimals([98123, 98124])).toBe(0);
    expect(decimals([])).toBe(0);
    expect(decimals([1e-9])).toBe(0);      // exponent notation = no decimal point → 0 (such values do not arrive, only must not break)
    expect([qty(0.52), qty(7.236), qty(42.34), qty(512.6), qty(1234), qty(56789)]).toEqual(['0.52', '7.24', '42.3', '513', '1.2k', '57k']);
  });
  it('totals and steps', () => {
    const c = cumulate([['2026-12-01T00:00:00Z', 5], ['2026-12-02T00:00:00Z', -8]]);
    expect(c.map(p => p[1])).toEqual([5, -3]);
    expect(steps([[1, 5]], v => v, v => v, 0, 2)).toBe('M0.0 0.0H1.0V5.0H2.0');
  });
  it('a single value does not divide by zero', () => expect(scale(3, 3, 0, 10)(3)).toBe(5));
  it('a missing value is a dash', () => { expect(price(null)).toBe('—'); expect(sg(undefined)).toBe('—'); expect(sg(-0.5, 1, '%')).toBe('−0.5%'); });
  it('exit reasons in words, an unknown one as it is', () => { expect(reasonKo('stop_loss_10pct')).toBe('Stop'); expect(reasonKo('calendar_d0+5')).toBe('Expiry'); expect(reasonKo('xyz')).toBe('xyz'); });
  it('LLM decision ledger and rebalancing reasons in words too', () => expect(['signal', 'stop', 'tp', 'trail', 'time', 'rebalance', 'tp_trail', null].map(reasonKo)).toEqual(['Decision changed', 'Stop', 'Target', 'Trailing target', 'Time limit', 'Rebalance', 'Target', '—']));
  it('state, parity, style and side codes in words, an unknown value as it is', () => expect(['ok', 'failed', 'active', 'none', 'revert', 'swing', 'xyz', '', null].map(ko)).toEqual(['normal', 'Failed', 'Active', 'None', 'reversion', 'hedge', 'xyz', '—', '—']));
  it('blocked entry reason: a code in words, an old record without a code as its text (the old English phrase spelled out)', () => {
    expect(blockKo('COIN_NOTIONAL_EXCEEDED', 'x')).toBe('Over the per-coin limit');
    expect(blockKo('NEW_CODE', 'x')).toBe('NEW_CODE');
    expect(blockKo(null, 'BTC 24h drop -17.1% — emergency pause')).toBe('BTC 24h drop -17.1% — new entries paused');
    expect(blockKo(null, 'Insufficient balance')).toBe('Insufficient balance');
  });
  it('decimals of condition values', () => expect([0.0001, -0.03, 0, 34.567, 48034.4, 1.4, null].map(condValue)).toEqual(['0.00010', '-0.03', '0', '34.57', '48,034', '1.4', 'none']));
  it('age', () => expect(ageText('2026-12-23T00:00:00Z', Date.parse('2026-12-23T00:10:00Z'))).toBe('10 min ago'));
  it('the manual order maximum does not pass the line the engine takes (real balance × 0.995)', () => {
    for (let i = 0; i < 20000; i++) {
      const real = ((i * 7919) % 60000) / 100 + ((i * 31) % 1000) / 100000, shown = Math.round(real * 100) / 100;      // the balance the screen gets = rounded to cents
      expect(orderRoom(shown)).toBeLessThanOrEqual(real * 0.995);
    }
    expect([orderRoom(0), orderRoom(0.004), orderRoom(500)]).toEqual([0, 0, 497.49]);
  });
  it('US session = winter 23:30–06:00, summer 22:30–05:00', () => {
    expect(usSession(new Date('2026-12-23T08:00:00Z'))).toEqual([23.5, 30]);
    expect(usSession(new Date('2026-07-01T08:00:00Z'))).toEqual([22.5, 29]);
  });
});
