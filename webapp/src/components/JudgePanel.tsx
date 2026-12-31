// LLM decision engine detail — summary → graphs and tables (12-11 user 'visuals rather than text') → folded decision reasons and exits table.
import { srv, t } from '../i18n';
import { Link } from 'react-router-dom';
import { cycleLabel, decisionRows } from '../lib/judge';
import { fmtPx, kstShort } from '../chart/model';
import { dayOnly } from '../lib/time';
import type { Judge } from '../api';
import JudgeViz from './JudgeViz';
import { ko, reasonKo } from '../board/lib';
import { pnlClass, usd } from '../lib/format';

const sideCls = (s: string) => (s === 'long' || s === '롱' ? 'up' : s === 'short' || s === '숏' ? 'down' : 'muted');
const sideKo = (s: string) => (s === 'long' ? t('long') : s === 'short' ? t('short') : s);

export default function JudgePanel({ j, us, book }: { j: Judge; us: boolean; book: string }) {
  const when = us ? dayOnly : kstShort;      // the US stock ledger knows only the session date of entries and exits (00:00 UTC that day) — turning it into a time adds a '09:00' that was never there (N-1)
  const maxAbs = Math.max(1e-9, ...j.exits.map(e => Math.abs(e.pnl_usd)));   // result bar = relative to the largest P&L
  const chart = (coin: string) => `/chart?strat=${j.chart.strat}&coin=${encodeURIComponent(coin)}&ex=${j.chart.ex}`;
  return (
    <>
      <div className="panel stats">
        <div><span>{t('Last decision')}</span>{cycleLabel(j.last.cycle, us)}</div>
        <div><span>{t('Status')}</span><b className={j.last.status === 'ok' ? 'up' : 'down'}>{ko(j.last.status)}</b>{j.fresh ? '' : <span className="down"> · {t('late')}</span>}</div>
        <div><span>{t('Model')}</span>{j.last.llm || '—'}</div>
        <div><span>{t('Exits in the last 90 days')}</span>{t('{n} trades', { n: j.n90 })}</div>
        <div><span>{t('P&L (virtual)')}</span><b className={pnlClass(j.pnl90)}>{usd(j.pnl90)}</b></div>
        <div><span>{t('Win rate')}</span>{j.winrate90 == null ? '—' : `${Math.round(j.winrate90 * 100)}%`}</div>
      </div>
      {j.viz ? <JudgeViz v={j.viz} us={us} book={book} /> : null}
      {!j.viz && j.open.length ? (
        <div className="panel"><b>{t('Open')} {j.open.length}</b>
          {j.open.map((p, i) => (
            <div key={i} className="jrow"><div><b>{p.coin}</b> <b className={sideCls(p.side)}>{sideKo(p.side)}</b> <span className="muted">{ko(p.mode)} · {t('entry {at}', { at: when(p.entry_at) })} · {fmtPx(p.entry_px)}</span> <Link to={chart(p.coin)}>{t('Chart')}</Link></div>
              <div className="jwhy" translate="no">{p.reason}</div></div>))}
        </div>) : null}
      <details className="panel"><summary><b>{t('Last decision — reasons by symbol (text)')}</b> <span className="muted">· {t('click to expand')}</span></summary>
        <div className="tscroll"><table><thead><tr><th>{t('Symbol')}</th><th>{t('Side')}</th><th>{t('Mode')}</th><th>{t('Confidence')}</th><th style={{ textAlign: 'left' }}>{t('Reason')}</th></tr></thead><tbody>
          {decisionRows(j.last.decisions).map(r => (
            <tr key={r.coin}><td><b>{r.coin}</b></td><td className={sideCls(r.side)}>{r.side}</td><td>{ko(r.mode)}</td><td>{r.confidence ?? ''}</td>
              <td className="jwhy" translate="no" style={{ textAlign: 'left' }}>{r.reason}</td></tr>))}
        </tbody></table></div>
        {Object.keys(j.last.failures || {}).length ? <div className="down">{t('Failures')}: {Object.entries(j.last.failures).map(([k, v]) => `${k} ${srv(String(v))}`).join(' · ')}</div> : null}
      </details>
      <div className="panel"><b>{t('Recent exits')}</b>
        {j.exits.length ? (
          <div className="tscroll"><table><thead><tr><th>{t('Symbol')}</th><th>{t('Side')}</th><th>{t('Entry → exit')}</th><th>{t('P&L')}</th><th>{t('Result')}</th><th>{t('Exit reason')}</th></tr></thead><tbody>
            {j.exits.map((e, i) => (
              <tr key={i}><td><b>{e.coin}</b></td><td className={sideCls(e.side)}>{sideKo(e.side)}</td>
                <td>{when(e.entry_at)} → {when(e.exit_at)}</td>
                <td className={pnlClass(e.pnl_usd)}>{usd(e.pnl_usd)}</td>
                <td><div className="jbar"><i className={e.pnl_usd >= 0 ? 'pos' : 'neg'} style={{ width: `${Math.round(50 * Math.abs(e.pnl_usd) / maxAbs)}%` }} /></div></td>
                <td title={e.exit_reason || ''}>{reasonKo(e.exit_reason)}</td></tr>))}
          </tbody></table></div>) : <div className="muted">{t('none')}</div>}
      </div>
    </>
  );
}
