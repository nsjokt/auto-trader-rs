import { useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { getEngines, getEquity, getOps } from '../api';
import { sparkPath } from '../lib/equity';
import ConfirmBox from '../components/ConfirmBox';
import Lost from '../components/Lost';
import { groupForView, type OpsItem } from '../lib/ops';
import { signed } from '../lib/format';
import { kst } from '../lib/time';
import { ko } from '../board/lib';
import { msg, srv, t } from '../i18n';
import * as P from '../board/panels';
import Term from '../components/Term';

/** What a check watches, in one plain sentence — keyed by the item key's prefix (the part before ':'). A check with none shows only the server's detail. */
const MEANS: Record<string, string> = {
  engine: msg('Watches whether each strategy program is running. A stopped strategy makes no new trades — check whether it was paused on purpose.'),
  parity: msg('Compares paper trades with a replay of the same rules. A gap, or a comparison not made yet, can point to a problem in the program.'),
  wallet: msg("Checks that each strategy's wallet holds at least the money its positions need."),
  job: msg('Checks that scheduled background jobs ran on time.'),
  judge: msg('Checks that the AI observation ledgers made their latest decision on time.'),
  mem: msg("Watches the server's free memory."),
  bot: msg('Checks that the alert and account-watch program reported recently.'),
  unmanaged: msg('Looks for positions no strategy is watching for stops.'),
  errors_24h: msg('Reads the program logs for error lines from the last 24 hours.'),
  margin: msg('Watches how far futures positions are from their liquidation price.'),
  degraded: msg('Watches for strategies running in a reduced mode.'),
  kimp: msg('Reads the current kimp values.'),
  marketdata: msg('Watches the price data service that strategies decide on.'),
  basiswatch: msg('Checks the basis watch job.'),
};
const meaning = (key: string) => { const k = key.split(':')[0]; return Object.prototype.hasOwnProperty.call(MEANS, k) ? t(MEANS[k]) : null; };

function Row({ i, explain = false }: { i: OpsItem; explain?: boolean }) {
  const m = explain ? meaning(i.key) : null;
  return (
    <div className="row">
      <span className={`dotl ${i.level}`} />
      <span className="sec muted">{srv(i.section)}</span>
      <span><b>{i.key.startsWith('parity:') ? <Term k="parity">{srv(i.label)}</Term> : srv(i.label)}</b> <span className="detail">{srv(i.detail)}</span>{m && <span className="mean">{m}</span>}</span>
      <span className="at muted">{i.at && i.at.length > 10 ? kst(i.at) : i.at ?? ''}</span>
    </div>
  );
}

function EquityPanel() {
  const q = useQuery({ queryKey: ['equity'], queryFn: () => getEquity('TOTAL') });
  const d = q.data;
  if (!d) return <div className="panel"><b>{t('Account equity')}</b> {q.isError ? <Lost what={t('Equity record')} why={(q.error as Error).message} /> : <span className="muted">{t('Loading…')}</span>}</div>;
  const pts = d.series.filter(p => p.reason === 'daily');
  const m = d.metrics;
  const pct = (v: number | null) => (v == null ? '—' : `${signed(v, 2)}%`);
  const last = [...d.series].reverse().find(p => p.equity != null);
  return (
    <div className="panel">
      <b>{t('Account equity')}</b>{' '}
      <span className="muted">{t('Recorded daily at 09:00 KST, {n} days', { n: m.days })}{last && last.equity != null ? ` · ${t('last')} $${Math.round(last.equity).toLocaleString()}` : ''}</span>{q.isError && <span className="down"> {t('Refresh failed — last value')}</span>}
      {pts.length >= 2
        ? <svg viewBox="0 0 300 60" style={{ width: '100%', height: 60, display: 'block', margin: '6px 0' }} preserveAspectRatio="none">
            <path d={sparkPath(pts.map(p => p.equity), 300, 60)} fill="none" stroke="currentColor" strokeWidth={1.5} vectorEffect="non-scaling-stroke" />
          </svg>
        : <div className="muted">{t('The curve is drawn once 2 days of daily records have built up')}</div>}
      <div className="muted" style={{ display: 'flex', gap: 12, flexWrap: 'wrap' }}>
        <span>{t('Total')} {pct(m.total_return_pct)}</span><span>{t('Max drawdown')} {pct(m.max_drawdown_pct)}</span>
        <span>Sharpe {m.sharpe ?? '—'}</span><span>Sortino {m.sortino ?? '—'}</span>
        <span title={t('Not annualised under 3 months')}>{t('Annualised')} {pct(m.cagr_pct)}</span>
      </div>
    </div>
  );
}

/** Ops screen — "is anything wrong right now". The server decides (dashboard/v2_ops.py); this only shows, and pauses/resumes. */
export default function OpsPage() {
  const ops = useQuery({ queryKey: ['ops'], queryFn: getOps });
  const engs = useQuery({ queryKey: ['engines', 'since_isolation'], queryFn: () => getEngines('since_isolation') });
  const [confirm, setConfirm] = useState<null | { engine: string; act: 'pause' | 'resume' }>(null);
  const d = ops.data;
  if (!d) return <div className="ops"><div className={`panel ${ops.isError ? 'down' : 'muted'}`}>
    {ops.isError ? `${t('Could not load the ops status — retrying in 10 seconds')} (${srv((ops.error as Error).message)})` : t('Loading…')}</div></div>;
  const g = groupForView(d.items);
  const reason = (e: string) => d.items.find(i => i.key === `engine:${e}`)?.detail ?? '';
  return (
    <div className="ops">
      <div className="summary panel">
        <span>{t('Problems')} <b className={d.counts.red ? 'down' : ''}>{d.counts.red}</b></span>
        <span>{t('Warnings')} <b style={{ color: d.counts.yellow ? '#d29922' : undefined }}>{d.counts.yellow}</b></span>
        <span>{t('OK')} <b>{d.counts.green}</b></span>
        <span className="muted" title={`${d.generated_at} (UTC)`}>{t('Updated')} {kst(d.generated_at)} KST</span>
        {ops.isError && <span className="down">{t('Refresh failed — last value')}</span>}
      </div>
      <div className="otop">
        <div className="panel">
          <b>{t('To check')} {g.problems.length}</b>
          {g.problems.length ? g.problems.map(i => <Row key={i.key} i={i} explain />) : <div className="muted">{t('none — all OK')}</div>}
        </div>
        <details className="panel okbox"><summary>{t('{n} OK', { n: g.ok.length })}<div className="muted">{g.ok.slice(0, 8).map(i => srv(i.label)).join(' · ')}{g.ok.length > 8 ? ' …' : ''}</div></summary>{g.ok.map(i => <Row key={i.key} i={i} />)}</details>
        <div className="board oprog"><P.Programs /></div>
      </div>
      <div className="obot">
        <div className="panel">
          <b>{t('Strategy states')}</b>{engs.isError && <Lost what={engs.data ? t('New engine list (below is the last value)') : t('Engine list')} why={(engs.error as Error).message} />}
          <table><thead><tr><th>{t('Engine')}</th><th>{t('State')}</th><th className="hide-sm"><Term k="parity">{t('Parity')}</Term></th><th /></tr></thead><tbody>
            {(engs.data?.engines ?? []).map(e => (
              <tr key={e.engine}>
                <td>{srv(e.label)}<div className="muted hide-sm" style={{ fontSize: 11 }}>{e.engine}</div></td>
                <td className={e.status === 'paused' || e.error ? 'down' : ''}>{e.error ? `${t('unreadable')} — ${srv(e.error)}` : e.status === 'paused' ? srv(reason(e.engine)) : ko(e.status)}</td>
                <td className="hide-sm">{ko(e.parity_badge)}</td>
                <td>{e.controllable && e.status !== 'off' &&
                  <button onClick={() => setConfirm({ engine: e.engine, act: e.status === 'paused' ? 'resume' : 'pause' })}>
                    {e.status === 'paused' ? t('Resume') : t('Pause')}</button>}</td>
              </tr>))}
          </tbody></table>
        </div>
        <EquityPanel />
        <div className="panel"><b>{t('Error lines in the last 24 hours')}</b>
          {d.errors_24h.length > 0 ? <pre>{d.errors_24h.map(srv).join('\n')}</pre> : <div><b style={{ fontSize: 22 }}>{t('{n} lines', { n: 0 })}</b><div className="muted">{t('When something goes wrong, the lines show up here as they are.')}</div></div>}</div>
      </div>
      {g.gray.length > 0 && <details className="panel"><summary className="muted">{t('{n} unmonitored', { n: g.gray.length })}</summary>
        {g.gray.map(i => <Row key={i.key} i={i} />)}</details>}
      {confirm && <ConfirmBox engine={confirm.engine} act={confirm.act} onClose={() => setConfirm(null)} />}
    </div>
  );
}
