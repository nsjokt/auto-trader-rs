// screen batch 17 — money lost if stopped and distance to the stop (M93.2). The screen test of the expected range (M99.3) is X1 in ui_qa15_tick, the calculation test is tests/unit/backtest/test_expected_range.py.
import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it } from 'vitest';
import { stopText } from '../chart/model';
import PositionCards from '../components/PositionCards';

const p: any = { position_id: 'a', symbol: 'SOL', side: 'long', size_usd: 200, opened_at: '2026-12-23T03:00:00Z', entry_price: 100, last_price: 110, unrealized_pct: 10, unrealized_usd: 20, sl_price: 95, tp_price: null };
it('T1 a long: distance from the price now, money from the entry price', () => { expect(stopText(p, 95, 110)).toBe('−13.6% from now · −$10.00 if hit'); });
it('T2 a short: the stop is above, and touching it loses money', () => { expect(stopText({ ...p, side: 'short' }, 105, 90)).toBe('+16.7% from now · −$10.00 if hit'); });
it('T3 a trailing stop that passed the entry keeps a profit', () => { expect(stopText(p, 104, 110)).toBe('−5.5% from now · +$8.00 if hit'); expect(stopText({ ...p, side: 'short' }, 96, 90)).toBe('+6.7% from now · +$8.00 if hit'); });
it('T4 says nothing it does not know', () => {
  for (const [q, stop] of [[p, null], [p, 0], [p, undefined], [{ ...p, side: '?' }, 95], [{ ...p, entry_price: null }, 95], [{ ...p, size_usd: null }, 95]] as any) expect(stopText(q, stop, 110)).toBe('');
  expect(stopText(p, 95, null)).toBe('−$10.00 if hit'); expect(stopText(p, 100, 100)).toBe('0.0% from now · $0.00 if hit');
});
it('T5 the engine card shows it, a hedge or a position without a stop does not', () => {
  const card = (q: any, hedge = false) => renderToStaticMarkup(<PositionCards positions={[q]} hedge={hedge} onPick={() => {}} />);
  expect(card(p)).toContain('−13.6% from now · −$10.00 if hit'); expect(card({ ...p, sl_price: null, tp_price: 120 })).not.toContain('if hit'); expect(card(p, true)).not.toContain('if hit');
});
