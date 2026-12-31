// M79 P1b: my Pine strategy results (only reads the files the host command scripts/pine_run.py made). All numbers are the server files as they are.
import { srv, t } from '../i18n';
import { useQuery } from '@tanstack/react-query';
import { Link, useParams } from 'react-router-dom';
import { getPine, getPineList } from '../api';
import { DetailView } from '../components/BacktestPanel';
import Verdicts from '../components/Verdicts';
import { pnlClass, usd } from '../lib/format';
import { kstFull } from '../lib/time';

export default function PinePage() {
  const { script, tag } = useParams();
  const list = useQuery({ queryKey: ['pine'], queryFn: getPineList, refetchInterval: false });
  const one = useQuery({ queryKey: ['pine', script, tag], queryFn: () => getPine(script!, tag!), enabled: !!(script && tag), refetchInterval: false });
  const rows = list.data?.results ?? [];
  // an unreadable or still-loading list is not drawn as 'no results' or 'no watches' (12-24 review O5)
  const wait = list.data ? null : <div className={list.isError ? 'down' : 'muted'} style={{ marginTop: 8 }}>{list.isError ? t('Could not read the list — {why}', { why: (list.error as Error).message }) : t('Loading…')}</div>;
  const d = one.data;
  return (
    <div className="page" style={{ padding: 12 }}>
      <Verdicts />
      {/* both are records of tools that are gone (2026-12-26): a copy without such records does not show them */}
      {(wait || rows.length > 0) && <div className="panel" style={{ marginTop: 10 }}>
        <b>{t('My Pine strategies')}</b>
        <div className="muted" style={{ marginTop: 4 }}>
          {t('Run = in the archive branch')} <code>archive/python-20261226</code> {t('the command')} <code>scripts/pine_run.py {t('file.pine')} --coin BTC</code> · {t('supported = market entries and exits only (limit, stop, pyramiding and partial exits are refused)')} ·
          {t('fills = the same path as ops paper (market order right after bar close, fee, slippage, funding) · sizing = fixed amount (differs from live)')}
        </div>
        {wait}
        <div style={{ overflowX: 'auto' }}><table className="trades" style={{ marginTop: 8, width: '100%' }}>
          <tbody>{rows.map(r => (
            <tr key={r.script + r.tag} className={r.script === script && r.tag === tag ? 'on' : ''}>
              <td><Link to={`/pine/${r.script}/${r.tag}`}>{r.file ?? `${r.script}/${r.tag}`}</Link></td><td>{r.error ? <span className="down">{srv(r.error)}</span> : `${r.coin} ${r.interval} ${r.market === 'perp' ? t('perpetual') : t('spot')}`}</td>
              <td>{r.error ? '' : r.reject.length ? <span className="down">{t('Refused')}</span> : r.n == null ? t('trade count unknown') : t('{n} trades', { n: r.n })}</td>
              <td style={{ textAlign: 'right' }} className={pnlClass(r.pnl_usd)}>{r.pnl_usd == null ? '' : usd(r.pnl_usd)}</td>
              <td className="muted" style={{ whiteSpace: 'nowrap' }}>{r.made_at ? kstFull(r.made_at) : ''}</td></tr>))}</tbody>
        </table></div>
      </div>}
      {((list.data?.watch ?? []).length > 0 || (list.data?.alert_log ?? []).length > 0) && <div className="panel" style={{ marginTop: 10 }}>
        <b>{t('Alert watch')}</b>
        <div className="muted" style={{ marginTop: 4 }}>
          {t('Turned off on 2026-12-26. Below is the past record')}
        </div>
        <div style={{ marginTop: 6 }}>{(list.data?.watch ?? []).map(w => <div key={w.script + w.coin + w.interval + w.market}>{w.script} · {w.coin} {w.interval} {w.market === 'perp' ? t('perpetual') : t('spot')}</div>)}</div>
        {(list.data?.alert_log ?? []).map((a, i) => (
          <div key={i} className="muted" style={{ marginTop: 4, fontSize: 12 }}>{kstFull(a.at)} {a.lines.join(' / ')}</div>))}
      </div>}
      {script && tag && !d && <div className={`panel ${one.isError ? 'down' : 'muted'}`} style={{ marginTop: 10 }}>{one.isError ? t('Could not read this result — {why}', { why: (one.error as Error).message }) : t('Loading result…')}</div>}
      {d && (
        <div className="panel" style={{ marginTop: 10 }}>
          <b>{d.script}</b> <span className="muted">{d.coin} {d.interval} · {d.start} ~ {d.end} · {t('per trade ${usd}', { usd: d.size_usd })}</span>
          {d.reject.length > 0 && <div className="down" style={{ marginTop: 6 }}>{t('Run refused')}: {d.reject.map(srv).join(' · ')}</div>}
          <div className="muted" style={{ marginTop: 6 }}>
            {t('Conversion check: {events} script signals ({entries} entries) · {trades} engine trades', { events: d.check.events, entries: d.check.entries, trades: d.check.engine_trades ?? '—' })}
            {d.open && d.open.length > 0 && ` · ${t('{n} positions open at the end (not valued)', { n: d.open.length })}`}
            {d.check.unfilled_last_bar > 0 && ` · ${t('{n} unfilled orders on the last bar', { n: d.check.unfilled_last_bar })}`}
            {d.check.risk_blocked_entries > 0 && <span className="down"> · {t('{n} entries blocked by ops risk limits (account drawdown etc.) — the same rule applies live', { n: d.check.risk_blocked_entries })}</span>}
          </div>
          {d.detail && <DetailView d={d.detail} />}
        </div>
      )}
    </div>
  );
}
