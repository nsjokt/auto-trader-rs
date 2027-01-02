import { useEffect, useState } from 'react';
import { store } from '../lib/storage';
import { Link } from 'react-router-dom';
import { useQueryClient } from '@tanstack/react-query';
import { bodyOf, TOKEN_KEY } from '../api';
import { ageText, tone } from '../board/lib';
import { nowLines, readOpen, windows, writeOpen } from '../board/home';
import Lost from '../components/Lost';
import Term from '../components/Term';
import { kst } from '../lib/time';
import { usd as money } from '../lib/format';
import { Manual } from '../board/manual';
import Modal from '../components/Modal';
import * as P from '../board/panels';
import { PnlCurve, type Item, type JourD, type PnlD, type WhyE } from '../board/panels';
import { PickProvider, Row, usePanel, usePick } from '../board/ui';
import '../board/board.css';
import { msg, srv, t } from '../i18n';

interface Top { engines: number; bad: { engine: string; label: string; why: string }[]; coin_usd: number | null; coin_error?: string; equity_usd: number | null; equity_error?: string; open_coin: number; open_equity: number | null; blocked_24h: number;
  unknown_orders: { engine: string; symbol: string; side: string }[]; trading: { trading_state: string; reason?: string }; at: string }
const usd = (v: number | null) => (v == null ? '—' : `$${v.toLocaleString('en-US', { minimumFractionDigits: 2, maximumFractionDigits: 2 })}`);

function StopBox({ act, onClose }: { act: 'stop' | 'resume'; onClose: () => void }) {
  const qc = useQueryClient(), [token, setToken] = useState(() => store.getItem(TOKEN_KEY) ?? ''), [msg, setMsg] = useState(''), [busy, setBusy] = useState(false);
  const run = async () => {
    setBusy(true);
    try {
      const r = await fetch(`/api/v2/board/entries/${act}`, { method: 'POST', headers: token ? { Authorization: `Bearer ${token}` } : {} }), b = await bodyOf(r);
      if (r.status === 401) { setMsg(t('Control token does not match')); return; }
      if (!r.ok || !b.ok) { setMsg(`${t('Failed')}: ${srv(b.error) ?? r.status}`); return; }
      if (token) store.setItem(TOKEN_KEY, token);
      qc.invalidateQueries({ queryKey: ['board', 'top'] });
      onClose();
    } catch { setMsg(t('Connection failed — check on screen whether it changed')); } finally { setBusy(false); }
  };
  return <Modal title={act === 'stop' ? t('Stop all new entries for the coin strategies?') : t('Allow new entries for the coin strategies again?')} onClose={onClose}>
    <span className="muted">{act === 'stop' ? t('Stops and exits of positions already open carry on. The two US stock strategies and manual paper orders are not stopped.') : t('New buys are possible from the next decision.')}</span>
    <input type="password" placeholder={t('Control token')} value={token} onChange={e => setToken(e.target.value)} />{msg && <span className="down">{msg}</span>}
    <span style={{ display: 'flex', gap: 8, justifyContent: 'flex-end' }}><button onClick={onClose}>{t('Cancel')}</button><button className="on" disabled={busy} onClick={run}>{act === 'stop' ? t('Stop new entries') : t('Allow again')}</button></span></Modal>;
}

/** Panel list (display order: quotes → decisions·orders → results → risk·holdings → market reference → ops. One row = widths summing to 24; 'why not buying' is three rows tall, so three panels stack on its right).
 *  The user chooses what to see — hidden panels are saved on this device and their data is not fetched. */
export const CARDS: [string, string, () => JSX.Element][] = [
  ['watch', msg('Watched symbols'), P.Watch], ['chart', msg('Chart'), P.Chart], ['book', msg('Order book'), P.Book], ['heat', msg('Moves today'), P.Heat],
  ['why', msg('Entry conditions by strategy · why not buying'), P.Why], ['manual', msg('Manual paper order'), Manual], ['flow', msg('Order flow · processing time'), P.Flow], ['tape', msg('Live fills'), P.Tape],
  ['pnl', msg('Realised P&L'), P.Pnl], ['journal', msg('Trade journal'), P.Journal], ['llm', msg('LLM decisions'), P.Llm],
  ['risk', msg('Risk limits'), P.Risk], ['positions', msg('Holdings and exposure'), P.Positions], ['corr', msg('Correlation between coins'), P.Corr], ['calendar', msg('Calendar'), P.Calendar],
  ['leadlag', msg('Lead · lag'), P.LeadLag], ['sessions', msg('Trading sessions'), P.Sessions], ['regime', msg('Market regime · bitcoin'), P.Regime],
  ['sentiment', msg('Sentiment gauge'), P.Sentiment], ['upprob', msg('Chance of a rise · bitcoin tomorrow'), P.UpProb], ['montecarlo', msg('Monte Carlo'), P.MonteCarlo],
  ['safety', msg('Safeguards'), P.Safety], ['brief', msg('Morning briefing'), P.Brief],
  ['checklist', msg('Pre-live checklist'), P.Checklist], ['daily', msg('Daily report · alerts'), P.Daily], ['programs', msg('Working programs'), P.Programs],
  ['syslog', msg('System log'), P.SysLog],
];
/** 'Details' on Home: every panel above, in four groups (each id in exactly one — a test checks). */
export const SECTIONS: [string, string, string[]][] = [
  ['market', msg('Market'), ['watch', 'chart', 'book', 'heat', 'tape', 'manual', 'corr', 'regime', 'sessions', 'calendar']],
  ['risk', msg('Risk'), ['risk', 'positions', 'safety', 'checklist']],
  ['records', msg('Records'), ['why', 'flow', 'pnl', 'journal', 'daily', 'brief', 'programs', 'syslog']],
  ['research', msg('Research'), ['llm', 'leadlag', 'sentiment', 'upprob', 'montecarlo']],
];
function CardPicker({ onClose }: { onClose: () => void }) {
  const { pick, set } = usePick();
  return <Modal title={t('Choose panels to show')} onClose={onClose}>
    <span className="muted">{t('Saved on this device. Hidden panels do not fetch data either.')}</span>
    <div className="cards">{CARDS.map(([id, name]) => <label key={id}><input type="checkbox" checked={!pick.hidden.includes(id)}
      onChange={e => set({ hidden: e.target.checked ? pick.hidden.filter(x => x !== id) : [...pick.hidden, id] })} /> {t(name)}</label>)}</div>
    <span style={{ display: 'flex', gap: 8, justifyContent: 'flex-end' }}><button onClick={() => set({ hidden: [] })}>{t('Show all')}</button><button className="on" onClick={onClose}>{t('Close')}</button></span></Modal>;
}

/** Home (M91 board → 12-29 first-time-user redesign): three cards answer 'is everything OK · how much have I made · what is it doing', and every panel from before sits below under 'Details'.
 *  Each panel and card fetches its own data; a card that cannot read one part says which part and shows the rest. */
export default function BoardPage() {
  return <PickProvider><Board /></PickProvider>;
}
function Board() {
  const q = usePanel<Top>('top', 5_000), d = q.data, [ask, setAsk] = useState<null | 'stop' | 'resume'>(null), pnl = usePanel<PnlD>('pnl', 30_000);
  const safety = usePanel<{ items: Item[] }>('safety', 30_000), why = usePanel<{ engines: WhyE[] }>('why'), jour = usePanel<JourD>('journal', 30_000);
  const { pick } = usePick(), [cards, setCards] = useState(false), hid = CARDS.filter(c => pick.hidden.includes(c[0])).length;
  const [now, setNow] = useState(Date.now);      // with neither an answer nor an error nothing would redraw and it would stay 'OK' — recount the age every 5 seconds
  useEffect(() => { const h = setInterval(() => setNow(Date.now()), 5000); return () => clearInterval(h); }, []);
  const [open, setOpen] = useState(readOpen), toggle = (id: string) => { const n = { ...open, [id]: !open[id] }; setOpen(n); writeOpen(n); };
  const stopped = !!d && d.trading.trading_state !== 'ACTIVE', old = q.isError || (!!d && now - Date.parse(d.at) > 60_000);
  const items = safety.data?.items, broken = items?.filter(i => i.ok === false) ?? [], unsure = items?.filter(i => i.ok == null) ?? [], kept = items?.filter(i => i.ok).length ?? 0;
  const safetyLost = safety.isError ? (safety.error as Error).message : null;      // also with an earlier answer: a safeguard may have broken since
  const problems = d ? d.unknown_orders.length + broken.length : 0, checks = d ? d.bad.length + unsure.length + (safetyLost ? 1 : 0) : 0;
  const level = !d ? (q.isError ? 'bad' : '') : old || (!problems && (stopped || checks)) ? 'warn' : problems ? 'bad' : items ? 'ok' : '';      // no all-clear before the safeguards were read
  const todo: [string, string][] = d ? [...d.unknown_orders.map(o => ['bad', `${t('Order with unknown result')}: ${o.symbol} ${o.side === 'buy' ? t('buy') : t('sell')}`] as [string, string]),
    ...broken.map(i => ['bad', `${srv(i.text)} — ${srv(i.detail)}`] as [string, string]), ...d.bad.map(b => ['warn', `${srv(b.label)} — ${srv(b.why)}`] as [string, string]),
    ...unsure.map(i => ['warn', `${srv(i.text)} — ${srv(i.detail)}`] as [string, string]), ...(safetyLost ? [['bad', t('{what} unreadable — {why}', { what: t('Safeguards'), why: safetyLost })] as [string, string]] : [])] : [];
  const sums = pnl.data ? windows(pnl.data.trades, now) : null, running = why.data?.engines.filter(e => !e.stale).length, lines = nowLines(why.data?.engines, jour.data?.trades);
  const held = d && d.open_equity != null ? d.open_coin + d.open_equity : null;
  return <div className="board">
    {d && d.unknown_orders.length > 0 && <div className="alarm"><b className="bad">{t('{n} orders with unknown result', { n: d.unknown_orders.length })}</b> {d.unknown_orders.map(o => `${o.symbol} ${o.side === 'buy' ? t('buy') : t('sell')}`).join(', ')}. {t('That strategy has stopped new entries and keeps checking.')}</div>}
    {d && d.bad.length > 0 && <div className="alarm">{d.bad.map(b => <div key={b.engine}><b className="bad">{srv(b.label)}</b> {srv(b.why)}</div>)}</div>}
    <div className="home">
      <section className={`hc lv-${level}`} data-card="ok"><h3>{t('① Is everything OK?')}</h3>
        {!d ? <span className={q.isError ? 'bad' : 'm'}>{q.isError ? t('Could not load the status — retrying ({err})', { err: (q.error as Error).message }) : t('Loading…')}</span> : <>
          <b className={`big ${level}`}>{old ? t('Screen frozen · value from {age}', { age: ageText(d.at, now) }) : problems ? `✕ ${t('Problems: {n}', { n: problems })}` : stopped ? t('New entries stopped') : checks ? t('Things to check: {n}', { n: checks }) : items ? `✓ ${t('Running normally')}` : t('Loading…')}</b>
          {why.data ? <span className="m">{running === why.data.engines.length ? t('{n} strategies are watching the market', { n: running ?? 0 }) : t('{n} of {total} strategies are watching the market', { n: running ?? 0, total: why.data.engines.length })}{why.isError && <span className="warn"> · {t('Refresh failed, previous value')}</span>}</span>
            : why.isError ? <Lost what={t('Strategy states')} why={(why.error as Error).message} /> : null}
          <span className="m"><Term k="paper">{t('Paper trading')}</Term> {t('— no real money is used')}</span>
          {todo.length > 0 && <div className="todo">{todo.slice(0, 4).map(([c, x], i) => <Link key={i} to="/ops" className="chk"><span className={c}>{x}</span><span className="m">›</span></Link>)}
            {todo.length > 4 && <Link to="/ops" className="chk m">{t('More on the Checks screen: {n} ›', { n: todo.length - 4 })}</Link>}</div>}
          <Row a={<Term k="safeguards">{t('Safeguards')}</Term>} b={items ? (kept === items.length ? t('All {n} kept', { n: items.length }) : t('{k} of {n} kept', { k: kept, n: items.length })) : safetyLost ? t('unreadable') : '…'}
            cls={items ? (broken.length ? 'bad' : kept < items.length || safetyLost ? 'warn' : 'ok') : safetyLost ? 'bad' : 'm'} />
          <Row a={t('Blocked today')} b={d.blocked_24h} />
          <Row a={t('Coin capital')} b={<b title={srv(d.coin_error)}>{d.coin_error ? t('unreadable') : usd(d.coin_usd)}</b>} /><Row a={t('US stocks')} b={<b title={srv(d.equity_error)}>{d.equity_error ? t('unreadable') : usd(d.equity_usd)}</b>} />
          <span className="hacts"><Link to="/ops">{t('Open the Checks screen ›')}</Link>
            {d.trading.trading_state !== 'HALTED' && <button className="stop" onClick={() => setAsk(stopped ? 'resume' : 'stop')}>{stopped ? t('Allow new entries again') : t('Stop all new entries')}</button>}</span></>}
      </section>
      <section className="hc" data-card="pnl"><h3>{t('② How much have I made?')}</h3>
        {pnl.isError && !pnl.data && <span className="bad" title={srv((pnl.error as Error).message)}>{t('Coin realised P&L unreadable')} — {srv((pnl.error as Error).message)}</span>}
        {!pnl.data && !pnl.isError && <span className="m">{t('Loading…')}</span>}
        {pnl.data && <>
          <b className={`big n ${tone(pnl.data.total)}`}>{money(pnl.data.total)}</b>
          <span className="m"><Term k="realised">{t('Realised P&L')}</Term> · {t('coins, interest excluded')} · {t('since {date}', { date: kst(pnl.data.since).slice(0, 5) })}{pnl.isError && <span className="warn"> · {t('Refresh failed, previous value')}</span>}</span>
          <PnlCurve d={pnl.data} />
          {sums ? ([[t('Today'), sums.today], [t('Last 7 days'), sums.d7], [t('Last 30 days'), sums.d30]] as const).map(([a, s]) => <Row key={a} a={a} b={`${money(s.pnl)} · ${t('{n} trades', { n: s.n })}`} cls={tone(s.pnl)} />)
            : <Lost what={t('Recent sums')} why={t('a trade row has no valid time or P&L')} />}
          <Row a={<Term k="drawdown">{t('Largest drop')}</Term>} b={money(pnl.data.max_dd)} cls={tone(pnl.data.max_dd)} /></>}
      </section>
      <section className="hc" data-card="now"><h3>{t('③ What is it doing now?')}</h3>
        {d ? <><b className="head">{held == null ? t('Coin positions held: {n} · stock holdings unknown', { n: d.open_coin }) : held === 0 ? t('Holding nothing right now') : t('Positions held: {n}', { n: held })}</b>
          <span className="m">{t('Open')}: {t('Coin')} {d.open_coin} · {t('Stock')} {d.open_equity ?? t('unknown')}</span></> : !q.isError && <span className="m">{t('Loading…')}</span>}
        {why.isError && <Lost what={t('Entry conditions')} why={(why.error as Error).message} />}
        {jour.isError && <Lost what={t('Trade journal')} why={(jour.error as Error).message} />}
        {lines.map((l, i) => <div className="nl" key={i}><span className="m n">{kst(l.at)}</span><span className={l.tone}>{l.text}</span></div>)}
        {!lines.length && why.data && jour.data && <span className="m">{t('No decisions or trades to show yet')}</span>}
        <Link to="/engines" className="go">{t('Why each strategy is or is not buying ›')}</Link>
      </section>
    </div>
    <div className="dets"><div className="dhead"><b>{t('Details')}</b><span className="m">{t('Every panel from before, in four groups — press one to open it')}</span>
      <button onClick={() => setCards(true)}>{t('Choose panels')}{hid ? ` · ${t('{n} hidden', { n: hid })}` : ''}</button></div>
      <div className="dtiles">{SECTIONS.map(([id, name, ids]) => { const shown = CARDS.filter(c => ids.includes(c[0]) && !pick.hidden.includes(c[0]));
        return <button key={id} className={`dtile${open[id] ? ' on' : ''}`} aria-expanded={!!open[id]} onClick={() => toggle(id)}><b>{t(name)} {open[id] ? '▾' : '▸'} <span className="m">{t('Panels: {n}', { n: shown.length })}</span></b><span className="m">{shown.map(c => t(c[1])).join(', ')}</span></button>; })}</div>
      {SECTIONS.filter(s => open[s[0]]).map(([id, name, ids]) => { const shown = CARDS.filter(c => ids.includes(c[0]) && !pick.hidden.includes(c[0]));
        return <div key={id} className="dsec"><h3>{t(name)}</h3>{shown.length ? <div className="grid">{shown.map(([k, , C]) => <C key={k} />)}</div> : <div className="m">{t("All panels in this group are hidden. Turn them back on with 'Choose panels'")}</div>}</div>; })}
    </div>
    {hid === CARDS.length && <div className="m" style={{ padding: 20, textAlign: 'center' }}>{t("All panels are hidden. Turn them back on with 'Choose panels' above")}</div>}
    {cards && <CardPicker onClose={() => setCards(false)} />}
    {ask && <StopBox act={ask} onClose={() => setAsk(null)} />}</div>;
}
