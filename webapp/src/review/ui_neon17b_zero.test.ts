// Neon XHigh round 2 12-25 (ui17b) item 4 — places where a shown number of 0 came out as 'loss −0.00%', '−0' or red. Failed on the code before the fix (b587628)
import { expect, it } from 'vitest';
import { srView } from '../chart/extras';
import { overlayFor } from '../chart/model';
import { buildMarkers } from '../components/chartModel';
import { pnlClass, signed } from '../lib/format';

it('chart overlay line and close marker do not emit loss -0.00% or −0', () => {
  const ov = overlayFor([{ side: 'long', entry_price: 100000, mark: 99996 }], [], 99996, [1700000000], false);
  expect(ov.lines[0].title).not.toContain('-0.00%');
  expect(ov.lines[0].title).not.toContain('loss');
  expect(ov.lines[0].title).toContain('unchanged 0.00%');
  const mks = buildMarkers(
    [{ opened_at: '2026-12-20T00:00:00Z', closed_at: '2026-12-20T01:00:00Z', symbol: 'ETH', side: 'long',
       size_usd: 100, pnl_usd: -0.4, pnl_pct: -0.4, entry_price: 100, exit_price: 99.6, reason: 'stop_loss' }],
    [], [Date.UTC(2026, 11, 20, 0) / 1000, Date.UTC(2026, 11, 20, 1) / 1000],
  );
  expect(mks.find(m => m.shape === 'circle')?.text).toBe('0');
});
it('the exit marks of past trades and of the overlay are the same', () => {
  const t = { opened_at: '2026-12-20T00:00:00Z', closed_at: '2026-12-20T01:00:00Z', side: 'long', pnl_usd: -0.4 };
  const bars = [Date.UTC(2026, 11, 20, 0) / 1000, Date.UTC(2026, 11, 20, 1) / 1000];
  expect(overlayFor([], [t], 1, bars, true).markers.find(m => m.shape === 'circle')?.text).toBe('0');
  expect(overlayFor([], [{ ...t, pnl_usd: -3.6 }], 1, bars, true).markers.find(m => m.shape === 'circle')?.text).toBe('−4');
  const v = srView([{ ein: bars[0], eout: bars[1], long: true, pnl: -0.4, entry: '', exit: '' } as any], [], bars[1], { f: 0, t: 9e9 });
  expect(v.markers.find(m => m.shape === 'circle')?.text).toBe('0');
});
it('colour follows the sign of the shown number', () => {
  expect([pnlClass(-0.004), pnlClass(0.004), pnlClass(-0.006), pnlClass(0.006), pnlClass(null), pnlClass(-0.4, 0)]).toEqual(['flat', 'flat', 'down', 'up', 'flat', 'flat']);
  expect([signed(-0.004, 2), signed(-0.4, 0), signed(2.5, 1)]).toEqual(['0.00', '0', '+2.5']);
});
it("no place glues a sign by hand onto a rounded shown number — only signed in lib/format (the third place '−0' came from)", () => {
  const src = import.meta.glob('../**/*.{ts,tsx}', { query: '?raw', import: 'default', eager: true }) as Record<string, string>;
  const bad = Object.entries(src).filter(([f]) => !f.includes('.test.') && f !== '../lib/format.ts').flatMap(([f, t]) =>
    t.split('\n').flatMap(l => (/\?\s*'(\+|gain \+)'\s*:/.test(l) && /toFixed|Math\.round/.test(l) ? [`${f}: ${l.trim().slice(0, 60)}`] : [])));
  expect(Object.keys(src).length).toBeGreaterThan(50);
  expect(bad).toEqual(["../lib/tradeContext.ts: const pct = (v: number) => minus(`${+v.toFixed(2) > 0 ? '+' "]);      // another shape that drops trailing zeros ('+5%') — the sign here too comes from the rounded value
});
