// Why paper trading made another profit than the replay of the same rules. The amounts come from the comparison (rust/at-jobs/src/parity.rs `gap`); they add up to the difference.
import type { Gap } from '../api';
import { msg, t } from '../i18n';
import { pnlClass, usd } from '../lib/format';
import { kstFull } from '../lib/time';
import Lost from './Lost';

/** Cause → its name and what it means. The keys are the server's (PARTS). */
export const CAUSES: Record<string, [string, string]> = {
  size: [msg('Bought another amount'), msg('The two run on different amounts of money, so the same trade is larger or smaller.')],
  entry: [msg('Entry price'), msg('Paper got in at another price than the replay.')],
  exit: [msg('Exit price'), msg('Both left at the same time, at different prices.')],
  exit_time: [msg('Left at another time'), msg('One side left earlier or is still holding.')],
  fees: [msg('Fees'), msg('Beyond what the different amount explains.')],
  funding: [msg('Funding'), msg('The payment every few hours while a perpetual is held.')],
  paper_only: [msg('Trades only paper made'), msg('The replay did not take them. This points to a problem in the program.')],
  replay_only: [msg('Trades only the replay made'), msg('Paper did not take them. This points to a problem in the program.')],
  stopped: [msg('Paper could not trade'), msg('The program was down, or a safety limit stopped the entry.')],
};

export default function GapPanel({ gap, error }: { gap?: Gap; error?: string }) {
  if (error) return <div className="panel"><Lost what={t('Paper against the replay')} why={error} /></div>;
  if (!gap) return null;      // no comparison for this strategy (stocks are compared by their trades)
  const rows = Object.entries(gap.parts).filter(([k, v]) => k !== 'rest' && Math.abs(v) >= 0.005).sort((a, b) => Math.abs(b[1]) - Math.abs(a[1])), rest = gap.parts.rest;
  const line = (k: string, name: string, why: string, v: number) => <li key={k} className="gapline"><div><b>{name}</b> <span className="muted">{why}</span></div><b className={pnlClass(v)}>{usd(v)}</b></li>;
  return (
    <div className="panel">
      <b>{t('Paper against the replay')}</b> <span className="muted">{t('closed trades since {day}', { day: gap.since })} · {t('As of')} {kstFull(gap.at)}{gap.stale && <span className="down"> · {t('old — the comparison has not run lately')}</span>}</span>
      <div className="stats" style={{ marginTop: 6 }}>
        <div><span>{t('Paper trading')}</span><b className={pnlClass(gap.paper)}>{usd(gap.paper)}</b></div>
        <div><span>{t('Replay')}</span><b className={pnlClass(gap.replay)}>{usd(gap.replay)}</b></div>
        <div><span>{t('Difference')}</span><b className={pnlClass(gap.paper - gap.replay)}>{usd(gap.paper - gap.replay)}</b></div>
      </div>
      <ul className="vlist">
        {rows.map(([k, v]) => line(k, t(CAUSES[k]?.[0] ?? k), t(CAUSES[k]?.[1] ?? ''), v))}
        {line('rest', t('Not explained'), gap.whole > 0 ? t('{n} of {all} pairs carry no prices that can be compared', { n: gap.whole, all: gap.pairs }) : t('What is left when everything above is taken away. It should be close to zero.'), rest)}
      </ul>
    </div>);
}
