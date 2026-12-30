import { useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { getBacktest, type BtDetail, type Stats } from '../api';
import { minus, pnlClass, usd } from '../lib/format';
import { kstFull } from '../lib/time';
import { ko, reasonKo } from '../board/lib';
import BenchLine, { type Bench } from './BenchLine';
import Lost from './Lost';
import Term from './Term';
import { msg, t as tr } from '../i18n';

// Settlement snapshot (scripts/settlement_report.py — the past re-run with the operating engine code). Only keys present are shown.
const up = (v: number) => minus(`${v > 0 ? '+' : ''}${v}%`);
const FIELDS: [string, string, (v: number) => string][] = [
  ['trades', msg('Trade count'), v => String(v)],
  ['win_pct', msg('Win rate'), v => minus(`${v}%`)],
  ['avg_pct', msg('Average per trade'), up],
  ['median_pct', msg('Median'), up],
  ['pf', msg('Profit factor (PF)'), v => String(v)],
  ['worst_pct', msg('Worst trade'), v => minus(`${v}%`)],
  ['max_dd_usd', msg('Max drawdown'), v => usd(v)],
  ['cagr_pct', msg('Annualised'), up],
  ['mdd_pct', msg('Max drawdown'), v => minus(`${v}%`)],
  ['total_pct', msg('Total'), up],
  ['pnl_usd', msg('Total P&L'), v => usd(v)],
];

export default function BacktestPanel({ bt, live, engine, error }: { bt: Record<string, unknown> | null; live: Stats; engine?: string; error?: string }) {
  if (error) return <div className="panel"><Lost what={tr('Backtest settlement')} why={error} /></div>;
  if (!bt) return <div className="panel muted">{tr('No backtest — this engine is not in the settlement snapshot')}</div>;
  const num = (k: string) => (typeof bt[k] === 'number' ? (bt[k] as number) : null);
  const since = (bt.first ?? bt.start ?? '') as string;
  const yearly = (bt.yearly ?? {}) as Record<string, number>;
  const btAvg = num('avg_pct');
  return (
    <div className="panel">
      <div className="muted" style={{ marginBottom: 6 }}>
        {tr('Backtest — operating engine replay · as of')} {String(bt.date ?? '')}{since ? ` · ${since}~` : ''} ·{' '}
        <a href="/app/settlement" target="_blank" rel="noreferrer" style={{ textDecoration: 'underline' }}>{tr('Full settlement')}</a>
      </div>
      <div className="stats">
        {FIELDS.filter(([k]) => num(k) != null).map(([k, label, f]) => (
          <div key={k}><span>{k === 'pf' ? <Term k="pf">{tr(label)}</Term> : tr(label)}</span><b className={k.includes('pct') || k.includes('usd') ? pnlClass(num(k)) : ''}>{f(num(k)!)}</b></div>
        ))}
      </div>
      <BenchLine cagr={num('cagr_pct')} bench={bt.bench as Bench | undefined} />
      {btAvg != null && live.avg_pct != null && (
        <div style={{ marginTop: 6 }}>{tr('Now (paper) average per trade')} <b className={pnlClass(live.avg_pct)}>{up(live.avg_pct)}</b>
          {' '}{tr('vs backtest')} <b className={pnlClass(btAvg)}>{up(btAvg)}</b> <span className="muted">{tr('(paper {n} trades — few trades make the comparison weak)', { n: live.n })}</span></div>
      )}
      {Object.keys(yearly).length > 0 && (
        <div className="muted" style={{ marginTop: 6, display: 'flex', gap: 12, flexWrap: 'wrap' }}>
          {tr('P&L by year')} {Object.entries(yearly).map(([y, v]) => <span key={y}>{y} <span className={pnlClass(v)}>{usd(v)}</span></span>)}
        </div>
      )}
      {engine && <BacktestDetail engine={engine} />}
    </div>
  );
}

// M79 P2 replay tester: total P&L and drawdown curves, monthly P&L, trade list (numbers from the server /api/v2/engines/{engine}/backtest).
function BacktestDetail({ engine }: { engine: string }) {
  const q = useQuery({ queryKey: ['backtest', engine], queryFn: () => getBacktest(engine), staleTime: 300_000 });
  if (q.isLoading) return <div className="muted" style={{ marginTop: 8 }}>{tr('Loading replay details…')}</div>;
  if (!q.data) return <Lost what={tr('Replay details')} why={(q.error as Error | null)?.message ?? tr('empty response')} />;
  return q.data.detail ? <DetailView d={q.data.detail} /> : <div className="muted" style={{ marginTop: 8 }}>{tr('This engine is not in the settlement trade list')}</div>;
}

export function DetailView({ d }: { d: BtDetail }) {
  const [all, setAll] = useState(false);
  const shown = all ? d.trades : d.trades.slice(0, 20);
  return (
    <div style={{ marginTop: 10 }}>
      <div className="muted">{tr('{n} replay trades', { n: d.n })} · {tr('Total')} <b className={pnlClass(d.pnl_usd)}>{usd(d.pnl_usd)}</b> · {tr('Max drawdown')} <b className="down">{usd(d.max_dd_usd)}</b></div>
      <Curve d={d} />
      <Monthly m={d.monthly} />
      <div className="muted" style={{ fontSize: 11 }}>{tr('Curve dates and table months are in UTC — trades at the start or end of a month may show a different month than in the trade list below (KST)')}</div>
      <table className="trades" style={{ marginTop: 8, width: '100%' }}>
        <thead><tr><th>{tr('Exit (KST)')}</th><th>{tr('Symbol')}</th><th>{tr('Side')}</th><th>{tr('Reason')}</th><th style={{ textAlign: 'right' }}>{tr('P&L')}</th></tr></thead>
        <tbody>{shown.map((t, i) => (
          <tr key={i}><td title={`${t.closed_at} (UTC)`}>{kstFull(t.closed_at)}</td><td>{t.symbol}</td><td>{ko(t.side)}</td><td title={t.reason ?? ''}>{reasonKo(t.reason)}</td>
            <td style={{ textAlign: 'right' }} className={pnlClass(t.pnl_usd)}>{usd(t.pnl_usd)}</td></tr>))}</tbody>
      </table>
      {d.trades.length > 20 && <button onClick={() => setAll(a => !a)} style={{ marginTop: 4 }}>{all ? tr('First 20 only') : tr('All {n}', { n: d.trades.length })}</button>}
    </div>
  );
}

function Curve({ d }: { d: BtDetail }) {
  const W = 600, H = 120, pts = d.curve;
  if (pts.length < 2) return null;
  const vs = pts.flatMap(p => [p.v, p.dd]), lo = Math.min(0, ...vs), hi = Math.max(0, ...vs), span = hi - lo || 1;
  const x = (i: number) => (i / (pts.length - 1)) * W, y = (v: number) => H - ((v - lo) / span) * H;
  const line = (k: 'v' | 'dd') => pts.map((p, i) => `${i ? 'L' : 'M'}${x(i).toFixed(1)},${y(p[k]).toFixed(1)}`).join('');
  return (
    <div style={{ marginTop: 6 }}>
      <svg viewBox={`0 0 ${W} ${H}`} preserveAspectRatio="none" style={{ width: '100%', height: H, display: 'block' }} role="img"
           aria-label={tr('Total P&L curve {from} ~ {to}', { from: pts[0].t.slice(0, 10), to: pts[pts.length - 1].t.slice(0, 10) })}>
        <line x1={0} x2={W} y1={y(0)} y2={y(0)} stroke="currentColor" strokeOpacity={0.25} vectorEffect="non-scaling-stroke" />
        <path d={`${line('dd')}L${W},${y(0)}L0,${y(0)}Z`} fill="#e5484d" fillOpacity={0.18} stroke="none" />
        <path d={line('v')} fill="none" stroke="#3e9bd6" strokeWidth={1.5} vectorEffect="non-scaling-stroke" />
      </svg>
      <div className="muted" style={{ display: 'flex', justifyContent: 'space-between', fontSize: 11 }}>
        <span>{pts[0].t.slice(0, 10)}</span><span>{tr('Blue = total P&L · red = drawdown from peak')}</span><span>{pts[pts.length - 1].t.slice(0, 10)}</span>
      </div>
    </div>
  );
}

const MONTHS = [msg('Jan'), msg('Feb'), msg('Mar'), msg('Apr'), msg('May'), msg('Jun'), msg('Jul'), msg('Aug'), msg('Sep'), msg('Oct'), msg('Nov'), msg('Dec')];

function Monthly({ m }: { m: Record<string, number> }) {
  const years = [...new Set(Object.keys(m).map(k => k.slice(0, 4)))].sort();
  const mm = ['01', '02', '03', '04', '05', '06', '07', '08', '09', '10', '11', '12'];
  return (
    <div style={{ overflowX: 'auto', marginTop: 6 }}>
      <table className="trades" style={{ fontSize: 12 }}>
        <thead><tr><th>{tr('Year')}</th>{mm.map((x, i) => <th key={x}>{tr(MONTHS[i])}</th>)}</tr></thead>
        <tbody>{years.map(yr => (
          <tr key={yr}><td>{yr}</td>{mm.map(x => { const v = m[`${yr}-${x}`]; return <td key={x} className={v == null ? 'muted' : pnlClass(v, 0)} style={{ textAlign: 'right' }}>{v == null ? '' : Math.round(v) || 0}</td>; })}</tr>))}
        </tbody>
      </table>
    </div>
  );
}
