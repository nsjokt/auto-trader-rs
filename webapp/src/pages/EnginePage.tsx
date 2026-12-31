import { srv, t } from '../i18n';
import { useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { Navigate, useNavigate, useParams, useSearchParams } from 'react-router-dom';
import { getEngine, getEngines, NotFound, PERIODS, type Period } from '../api';
import ConfirmBox from '../components/ConfirmBox';
import EngineChart from '../components/EngineChart';
import EngineList, { EngineSelect } from '../components/EngineList';
import PeriodPicker from '../components/PeriodPicker';
import PositionCards from '../components/PositionCards';
import StatsBar from '../components/StatsBar';
import BacktestPanel from '../components/BacktestPanel';
import GapPanel from '../components/GapPanel';
import TradeTable from '../components/TradeTable';
import JudgePanel from '../components/JudgePanel';
import Lost from '../components/Lost';
import TradeContext from '../components/TradeContext';
import { pnlClass, usd, usdPct } from '../lib/format';
import { detailView, findTrade, tradeKey } from '../lib/selection';
import { kst } from '../lib/time';
import { condValue, ko } from '../board/lib';
import { whyLine } from '../board/home';
import type { WhyE } from '../board/panels';
import { usePanel } from '../board/ui';
import Term from '../components/Term';
import { store } from '../lib/storage';
import { about, words } from '../lib/strategy';

const MORE_KEY = 'at.engine.more';

/** 'Right now — why isn't it buying?': the same entry-conditions data as the board panel, for one strategy. When it holds something it says so instead. */
function NowWhy({ engine, held }: { engine: string; held: number }) {
  const q = usePanel<{ engines: WhyE[] }>('why'), e = q.data?.engines.find(x => x.engine === engine), i = e?.items[0];
  return (
    <div className="panel nowwhy">
      <span className="muted">{t("Right now — why isn't it buying?")}</span>
      {held > 0 ? <b>{t('It is holding {n} position(s), so it is watching for an exit rather than an entry — see below.', { n: held })}</b>
        : q.isError && !q.data ? <Lost what={t('Entry conditions')} why={(q.error as Error).message} />
        : !q.data ? <span className="muted">{t('Loading…')}</span>
        : !e ? <span className="muted">{t('This strategy reports no entry conditions.')}</span>
        : <>
          <b>{whyLine(e)?.text ?? (e.stale ? t('This strategy is stopped ({why})', { why: e.note ?? t('unknown') }) : e.judged_at ? t('No values compared') : t('No decision yet'))}</b>
          {i && i.n > 0 && <>
            <div className="wbar" role="img" aria-label={t('{met} of {total} conditions met', { met: i.met, total: i.n })}><i style={{ width: `${(100 * i.met) / i.n}%` }} /></div>
            {i.conds.map(c => <div className="wcond" key={c.what}><span className={c.side === 0 ? 'down' : 'up'}>{c.side === 0 ? '✕' : '✓'} {srv(c.what)}</span>
              <span>{condValue(c.v)} <span className="muted">/ {condValue(c.line)}</span></span></div>)}
            {e.total > 1 && <span className="muted">{t('Only those closest to the conditions, of {n} symbols', { n: e.total })} · {srv(i.who)}</span>}
            {e.judged_at && <span className="muted">{t('decided {at}', { at: kst(e.judged_at) })} · {t('Value / threshold')}</span>}</>}
        </>}
    </div>
  );
}

export default function EnginePage() {
  const { engine } = useParams();
  const [sp, setSp] = useSearchParams();
  const nav = useNavigate();
  const raw = sp.get('period') as Period | null;
  const period: Period = PERIODS.some(p => p.v === raw) ? raw! : 'since_isolation';
  const list = useQuery({ queryKey: ['engines', period], queryFn: () => getEngines(period) });
  const detail = useQuery({
    queryKey: ['engine', engine, period], queryFn: () => getEngine(engine!, period), enabled: !!engine,
    retry: (n, e) => !(e instanceof NotFound) && n < 1,
  });
  const [confirm, setConfirm] = useState<null | 'pause' | 'resume'>(null);
  const [more, setMore] = useState(() => store.getItem(MORE_KEY) === '1'), showMore = more || sp.has('trade');      // a link to a picked trade opens it

  const engines = list.data?.engines ?? [];
  if (!engine && engines.length) return <Navigate to={`/engines/${engines[0].engine}?period=${period}`} replace />;

  const setParam = (d: Record<string, string | null>) => {      // several at once — separate calls would each undo the one before
    const n = new URLSearchParams(sp);
    for (const [k, v] of Object.entries(d)) if (v == null) n.delete(k); else n.set(k, v);
    setSp(n, { replace: true });
  };
  const goEngine = (e: string) => nav(`/engines/${e}?period=${period}`);

  const d = detail.data;
  const selected = d ? findTrade(d.trades, sp.get('trade')) : null;
  const view = detailView(detail.error, d, detail.error instanceof NotFound);
  const symbol = sp.get('symbol') && d?.symbols.includes(sp.get('symbol')!) ? sp.get('symbol')! : d?.symbols[0];
  const row = engines.find(e => e.engine === engine);

  const sm = list.data?.summary;
  const openN = engines.reduce((a, e) => a + e.open, 0);
  const bad = engines.filter(e => e.parity_badge !== 'ok' && e.parity_badge !== 'none').length;

  return (
    <>
      <div className="summary">
        <span>{t('Capital')} <b>{list.data ? usd(list.data.capital_usd).replace('+', '') : '—'}</b></span>
        <span title={t('Coin engines in the list + virtual interest + retired engines (realised P&L)')}>{t('Coin account P&L')} <b className={pnlClass(sm?.account.pnl_usd)}>{sm ? usdPct(sm.account.pnl_usd, sm.account.pnl_pct) : '—'}</b></span>
        {sm?.equity && <span title={t('Stock engines use a separate wallet ({usd}) — unrealised P&L', { usd: usd(sm.equity.alloc_usd).replace('+', '') })}>{t('Stock wallet')} <b className={pnlClass(sm.equity.pnl_usd)}>{usdPct(sm.equity.pnl_usd, sm.equity.pnl_pct)}</b></span>}
        <span>{t('Open')} <b>{list.data ? openN : '—'}</b>{engines.some(e => e.error) && <span className="down"> + {t('unreadable engines')}</span>}</span>
        {sm?.exposure?.buckets.map(b => (
          <span key={`${b.asset_class}-${b.currency}`} title={t('{n} open positions ({hedge} hedge legs) — entry amount in dollars, not market value', { n: b.n, hedge: b.hedge_n })}>
            {b.asset_class === 'crypto' ? t('Coin') : b.asset_class === 'equity' ? t('Stock') : b.asset_class} {b.currency} {t('net')} <b>{usd(b.net_usd)}</b>
            <span className="muted"> ({t('long')} {usd(b.long_usd).replace('+', '')} · {t('short')} {usd(b.short_usd).replace('+', '')})</span>
          </span>))}
        {!!sm?.exposure?.unknown.n && <span className="muted" title={t('Positions with no leg in the placement list, or with unknown side or amount — not in the totals above')}>{t('{n} unclassified', { n: sm.exposure.unknown.n })}</span>}
        <span title={srv(list.data?.parity_error)}><Term k="parity">{t('Parity to check')}</Term> <b className={bad ? 'down' : ''}>{!list.data ? '—' : list.data.parity_error ? t('unknown') : bad}</b></span>
        <Lost what={t('Capital')} why={list.data?.capital_error} /><Lost what={t('Allocated capital')} why={list.data?.alloc_error} /><Lost what={t('Parity result')} why={list.data?.parity_error} />
        {sm?.pre_isolation && <span className="muted"><Term k="isolation">{t('Includes records before 11-21 (before wallet isolation — for reference)')}</Term></span>}
        <span className="periods"><PeriodPicker value={period} onChange={p => {
          const n = new URLSearchParams(sp);
          n.set('period', p); n.delete('trade');   // another period may not have that trade
          setSp(n, { replace: true });
        }} /></span>
      </div>
      <div className="layout">
        {list.isError ? <div className="panel down">{t('Could not load the engine list')} — {srv((list.error as Error).message)}</div>
          : <EngineList engines={engines} selected={engine} onSelect={goEngine} extras={sm?.extras} />}
        <div className="right">
          <EngineSelect engines={engines} selected={engine} onSelect={goEngine} />
          {sm && sm.extras.length > 0 && <div className="emobile-x muted">{sm.extras.map(x => `${srv(x.label)} ${usd(x.pnl_usd)}`).join(' · ')}</div>}
          {view === 'notfound' ? <div className="panel">{t('Engine not found')}: {engine}</div>
            : view === 'error' ? <div className="panel down">{t('Could not load — retrying in 10 seconds')} ({srv((detail.error as Error | null)?.message)})</div>
            : view === 'loading' || !d ? <div className="panel muted">{t('Loading…')}</div>
            : <>
              {detail.isError && <div className="panel down">{t('Refresh failed — showing the last values received')}</div>}
              <div className="panel head">
                <b style={{ fontSize: 15 }}>{srv(d.label)}</b>
                <span className="muted">{d.engine} · {d.judge ? t('Virtual ledger (no real orders)') : `${ko(d.exchange)} ${d.tf}`}</span>
                <span className="muted asof" title={`${d.as_of} (UTC)`}>{t('As of')} {kst(d.as_of)} KST</span>
                {row && row.controllable && row.status !== 'off' &&
                  <button onClick={() => setConfirm(row.status === 'paused' ? 'resume' : 'pause')}>
                    {row.status === 'paused' ? t('Resume') : t('Pause')}</button>}
              </div>
              {row && <div className="panel about"><b>{t('What does this strategy do?')}</b> {about(row.group, row.about).long}
                {words(row.terms).length > 0 && <div className="muted">{t('Words used here')}: {words(row.terms).map(([k, w]) => <span key={k} className="word"><Term k={k}>{t(w)}</Term></span>)}</div>}</div>}
              {d.judge ? <JudgePanel j={d.judge} us={d.engine === 'live_judge_us'} book={d.engine} /> : <>
              <NowWhy engine={d.engine} held={d.positions.length} />
              <PositionCards positions={d.positions} hedge={!!d.hedge} dateOnly={d.exchange === 'equity'}
                onPick={s => setParam({ trade: null, symbol: s })} />
              <div className="muted">{t('Results')} · <Term k="paper">{t('Paper trading')}</Term> · <Term k="replay">{t('Replay')}</Term></div>
              <StatsBar stats={d.stats} equity={d.exchange === 'equity'} />
              <Lost what={t('Allocated capital')} why={d.alloc_error} />
              <BacktestPanel bt={d.backtest} live={d.stats} engine={showMore ? d.engine : undefined} error={d.backtest_error} />
              <GapPanel gap={d.gap} error={d.gap_error} />
              <button className="more" aria-expanded={showMore} onClick={() => { setMore(!showMore); store.setItem(MORE_KEY, showMore ? '0' : '1'); if (showMore) setParam({ trade: null }); }}>
                {showMore ? t('Hide the trade list, monthly table and curves') : t('Show the trade list, monthly table and curves ›')}</button>
              {showMore && <>
              {symbol ? <>
                {d.symbols.length > 1 && <div style={{ display: 'flex', gap: 4, flexWrap: 'wrap' }}>
                  {d.symbols.map(s => <button key={s} className={s === symbol ? 'on' : ''}
                    onClick={() => setParam({ symbol: s })}>{s}</button>)}</div>}
                <EngineChart engine={d.engine} symbol={symbol} trades={d.trades} positions={d.positions} selected={selected} />
              </> : <div className="panel muted">{t('No trades or holdings in this period')}</div>}
              <TradeTable trades={d.trades} selected={selected ? d.trades.indexOf(selected) : null} onSelect={i => {
                const n = new URLSearchParams(sp);
                n.set('trade', tradeKey(d.trades[i])); n.set('symbol', d.trades[i].symbol);
                setSp(n, { replace: true });
              }} />
              {selected && <TradeContext engine={d.engine} openedAt={selected.opened_at} symbol={selected.symbol} />}
              </>}
              </>}
            </>}
        </div>
      </div>
      {confirm && engine && <ConfirmBox engine={engine} act={confirm} onClose={() => setConfirm(null)} />}
    </>
  );
}
