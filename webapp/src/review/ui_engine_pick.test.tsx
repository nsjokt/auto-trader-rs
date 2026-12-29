import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it, vi } from 'vitest';
const R = vi.hoisted(() => ({ sets: [] as string[], pick: null as null | ((s: string) => void) }));
vi.mock('react-router-dom', async orig => ({ ...(await orig<any>()), useParams: () => ({ engine: 'e' }), useNavigate: () => () => {}, Navigate: () => null,
  useSearchParams: () => [new URLSearchParams('trade=K&symbol=ETH'), (n: URLSearchParams) => { R.sets.push(String(n)); }] }));
vi.mock('../components/PositionCards', () => ({ default: (p: any) => { R.pick = p.onPick; return null; } }));
vi.mock('../components/EngineChart', () => ({ default: () => null }));
import EnginePage from '../pages/EnginePage';
it('pressing a holding card releases the picked trade', () => {
  const stats = { n: 0, pnl_usd: null, wins: 0, winrate: null, avg_pnl_usd: null, worst_pnl_usd: null, avg_pct: null, alloc_usd: null, pnl_pct: null };
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  qc.setQueryData(['engines', 'since_isolation'], { period: 'since_isolation', capital_usd: 1000, engines: [] });
  qc.setQueryData(['engine', 'e', 'since_isolation'], { engine: 'e', label: 'Name', exchange: 'okx', tf: '2h', symbols: ['ETH', 'SOL'], backtest: null, judge: null, as_of: '2026-12-27T00:00:00Z', stats, positions: [], trades: [] });
  renderToStaticMarkup(<QueryClientProvider client={qc}><EnginePage /></QueryClientProvider>);
  R.pick!('SOL');
  expect(R.sets[R.sets.length - 1]).toBe('symbol=SOL');
});
