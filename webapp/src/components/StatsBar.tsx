import type { Stats } from '../api';
import { pnlClass, usd, usdPct } from '../lib/format';
import { t } from '../i18n';
import Term from './Term';

/** equity = stock engine: P&L is curve end − start (holdings valued in, virtual cash interest out), so it is not 'realised' (12-24 review O3). */
export default function StatsBar({ stats, equity = false }: { stats: Stats; equity?: boolean }) {
  const wr = stats.winrate == null ? '—' : `${Math.round(stats.winrate * 100)}%`;
  return (
    <div className="panel stats">
      <div><span>{equity ? <Term k="unrealised">{t('Unrealised P&L (excl. interest)')}</Term> : <Term k="realised">{t('Realised P&L')}</Term>}{stats.alloc_usd ? ` ${t('(vs allocated {usd})', { usd: usd(stats.alloc_usd).replace('+', '') })}` : ''}</span>
        <b className={pnlClass(stats.pnl_usd)}>{usdPct(stats.pnl_usd, stats.pnl_pct)}</b></div>
      <div><span>{t('Trade count')}</span><b>{stats.n}</b></div>
      <div><span><Term k="winrate">{t('Win rate')}</Term></span><b>{wr}</b></div>
      <div><span>{t('Average per trade')}</span><b className={pnlClass(stats.avg_pnl_usd)}>{usdPct(stats.avg_pnl_usd, stats.avg_pct)}</b></div>
      <div><span>{t('Largest losing trade')}</span><b className={pnlClass(stats.worst_pnl_usd)}>{usd(stats.worst_pnl_usd)}</b></div>
    </div>
  );
}
