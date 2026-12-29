// Neon XHigh 12-25 (ui17web) items 6·7 — failed on the code before the fix (14f48b6)
import { Manual } from '../board/manual';
import { Positions } from '../board/panels';
import { PickProvider } from '../board/ui';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { expect, it } from 'vitest';
import { pnlText, usd } from '../lib/format';
import { renderToStaticMarkup } from 'react-dom/server';
import { sg } from '../board/lib';

it('R6 sibling formatters do not emit −0 / −0.0 / −$0.00', () => {
  expect(sg(-0.4, 0)).toBe('0');
  expect(sg(-0.04, 1, 's')).toBe('0.0s');
  expect(usd(-0.004)).toBe('$0.00');
  expect(pnlText(-0.004, -0.004)).not.toContain('−0.00');
  expect(pnlText(-0.004, -0.004)).toContain('unchanged');
});

it('R7 manual position shows distance to stop when server provides last_price', () => {
  const qc = new QueryClient({ defaultOptions: { queries: { enabled: false } } });
  qc.setQueryData(['board', 'manual'], {
    start: 1000, coins: ['SOL'], min_usd: { SOL: 5 },
    engine: { state: 'running', fault: null, stale: false, block: null, no_px_s: null },
    cash: 900, realized: 0, requests: [], trades: [],
    positions: [{ id: 'manual_1', symbol: 'SOL', side: 'short', entry_price: 100, stop: 103, size_usd: 100, last_price: 98, unrealized_usd: 2 }],
  });
  const html = renderToStaticMarkup(
    <QueryClientProvider client={qc}><PickProvider><Manual /></PickProvider></QueryClientProvider>,
  );
  expect(html).toContain('+5.1% from now');
});

it('a holding valued at its buying price is said as such, not as an unreadable wallet', () => {
  const qc = new QueryClient({ defaultOptions: { queries: { enabled: false } } });
  qc.setQueryData(['board', 'positions'], { equity: [{ symbol: 'XLE', side: 'long', usd: 1000, pnl: null }], coin: [], share: { equity: 50, coin: 0, cash: 50 }, unread: [], noted: ['ETF — XLE has no close (written at its buying price)'] });
  const html = renderToStaticMarkup(<QueryClientProvider client={qc}><PickProvider><Positions /></PickProvider></QueryClientProvider>);
  expect(html).toContain('XLE has no close (written at its buying price)'); expect(html).not.toContain('Unreadable');
});
