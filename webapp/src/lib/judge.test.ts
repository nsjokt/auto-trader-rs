import { describe, expect, it } from 'vitest';
import { decisionRows, cycleLabel } from './judge';

describe('LLM decision table', () => {
  it('entry decisions (long, short) first, idle after · side in words', () => {
    const r = decisionRows({ BTC: { direction: 'flat', reason: 'a' }, SOL: { direction: 'short', mode: 'revert', confidence: 2, reason: 'b' }, ETH: { direction: 'long', reason: 'c' } });
    expect(r.map(x => [x.coin, x.side])).toEqual([['ETH', 'long'], ['SOL', 'short'], ['BTC', 'idle']]);
  });
  it('cycle display: coin = KST time, US = session date', () => {
    expect(cycleLabel('2026-12-09T21:00:00+00:00', false)).toBe('12/10 06:00 KST');
    expect(cycleLabel('2026-12-09', true)).toBe('2026-12-09 after the US session close');
    expect(cycleLabel(null, false)).toBe('—');
  });
});

import { cycleSec, cycleShort, cellLook, equityPoints } from './judge';
describe('LLM decision visualisation (12-11)', () => {
  it('cycle → UTC seconds (US = date, coin = ISO), short column names', () => {
    expect(cycleSec('2026-12-10')).toBe(Date.UTC(2026, 11, 10) / 1000);
    expect(cycleSec('2026-12-11T00:02:00+00:00')).toBe(Date.UTC(2026, 11, 11, 0, 2) / 1000);
    expect(cycleShort('2026-12-10', true)).toBe('12-10');
    expect(cycleShort('2026-12-11T00:02:00+00:00', false)).toBe('12-11 09h');   // KST
  });
  it('cell colour = side, strength = confidence (1–3), empty cell = failure / no record', () => {
    expect(cellLook({ d: 'long', c: 3 })).toEqual({ bg: 'rgba(38,166,154,1)', txt: 'long' });
    expect(cellLook({ d: 'short', c: 1 }).bg).toBe('rgba(239,83,80,0.4)');
    expect(cellLook({ d: 'flat', c: 2 }).txt).toBe('·');
    expect(cellLook(undefined)).toEqual({ bg: 'transparent', txt: '' });
  });
  it('P&L line: ascending time, the last value for the same time', () => {
    expect(equityPoints([{ cycle: '2026-12-10', total: 1 }, { cycle: '2026-12-09', total: 2 }, { cycle: '2026-12-10', total: 3 }]))
      .toEqual([{ time: Date.UTC(2026, 11, 9) / 1000, value: 2 }, { time: Date.UTC(2026, 11, 10) / 1000, value: 3 }]);
  });
});

import { secLabel } from './judge';
describe('P&L chart axis (12-11)', () => {
  it('US = MM-DD, coin = MM-DD HHh (KST) — showing only the day did not tell 4-hour cycles apart', () => {
    expect(secLabel(Date.UTC(2026, 11, 10) / 1000, true)).toBe('12-10');
    expect(secLabel(Date.UTC(2026, 11, 10, 20, 2) / 1000, false)).toBe('12-11 05h');
  });
});
