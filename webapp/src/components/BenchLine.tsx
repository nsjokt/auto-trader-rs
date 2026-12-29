import { signed } from '../lib/format';
import { t } from '../i18n';

/** The two benchmarks next to backtest numbers (M100.1) — buy and hold and deposit over the same period. Computed by the server backtest/replay/report.py `bench`. */
export interface Bench { years: number; hold: { total_pct: number; cagr_pct: number; mdd_pct: number; name?: string } | null; cash: { cagr_pct: number } }
const pc = (x: number) => `${signed(Math.round(x * 10) / 10, 1)}%`;

export default function BenchLine({ cagr, bench, name }: { cagr: number | null | undefined; bench: Bench | null | undefined; name?: string }) {
  if (!bench) return null;
  const h = bench.hold;
  return (
    <div className="muted" title={t('Buy and hold = buy on day one and hold to the end (no costs). Deposit = the configured rate compounded the same every year. A return below holding still means something if the drawdown is much smaller.')}>
      {t('Annualised over the same period ({years} years): strategy', { years: bench.years })} <b>{cagr == null ? '—' : pc(cagr)}</b> · {h
        ? <>{h.name ?? name} {t('buy and hold')} <b>{pc(h.cagr_pct)}</b>({t('drawdown {pct}', { pct: pc(h.mdd_pct) })})</>
        : t('No holding comparison (a strategy that buys the price gap between two markets)')} · {t('deposit')} <b>{pc(bench.cash.cagr_pct)}</b>
    </div>);
}
