import { describe, expect, it } from 'vitest';
import { barTime, dayOnly, holdText, kst, kstFull, toSec } from './time';

describe('time', () => {
  it('dayOnly = a value known only by date shows only the date (no made-up 09:00)', () => {
    expect(dayOnly('2026-12-01T00:00:00Z')).toBe('12/01'); expect(dayOnly('2026-12-01T00:00:00')).toBe('12/01');
    expect(kst('2026-12-01T00:00:00Z')).toBe('12/01 09:00');      // the time kst() adds when it draws the same value
  });
  it('barTime = last bar at or before that time', () => {
    expect(barTime(1000, [0, 600, 1200])).toBe(600);
    expect(barTime(1200, [0, 600, 1200])).toBe(1200);
    expect(barTime(-5, [0, 600, 1200])).toBe(0);
  });
  it('entry and exit in the same bar get the same bar value', () => {
    const bars = [0, 7200, 14400];
    expect(barTime(7300, bars)).toBe(barTime(14000, bars));
  });
  it('kst display', () => {
    expect(kst('2026-12-04T22:00:17Z')).toBe('12/05 07:00');
  });
  it('kstFull = with the year, a value without a time zone is read as UTC', () => {
    expect(kstFull('2026-12-16T18:00:03')).toBe('2026-12-17 03:00');        // backtest trade table (no time zone shown)
    expect(kstFull('2026-12-16T18:00:03Z')).toBe('2026-12-17 03:00');
    expect(kstFull('2026-12-31T20:00:00+00:00')).toBe('2027-01-01 05:00');  // year rollover
    expect(kstFull('odd value')).toBe('odd value');
  });
  it('toSec', () => {
    expect(toSec('1970-01-01T00:10:00Z')).toBe(600);
  });
  it('holdText', () => {
    const now = toSec('2026-12-05T00:00:00Z');
    expect(holdText('2026-12-04T22:00:00Z', now)).toBe('2 h');
    expect(holdText('2026-12-01T00:00:00Z', now)).toBe('day 4');
  });
});
