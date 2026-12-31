import { useMemo, useState } from 'react';
import { Link } from 'react-router-dom';
import type { Candle, Position, Trade } from '../api';
import { CandleChart } from '../components/EngineChart';
import Lost from '../components/Lost';
import { kst } from '../lib/time';
import { blockKo, condValue, cumulate, decimals, extent, poly, press, price, qty, reasonKo, scale, sg, steps, tone, usSession, type Pt } from './lib';
import { marketQuery, tfKo, tfSec, venueKo } from './pick';
import { msg, srv, t as tr } from '../i18n';
import { Age, AMBER, BLUE, Card, CYAN, GREEN, INK, MUTE, neverGot, RED, Row, usePanel, usePick, VIOLET } from './ui';

const day = (iso: string) => kst(iso).slice(0, 5);

// ── Market — clicking a symbol switches the chart, order book and trades to it. The user edits the lists (saved on this device) ──
interface Market { watch: { coin: string; px: number | null; chg: number | null; line: number[]; error?: string }[]; heat: { coin: string; chg: number | null; error?: string }[] }
const EditBtn = ({ on, set }: { on: boolean; set: (v: boolean) => void }) => <button className="mini" aria-pressed={on} onClick={() => set(!on)}>{on ? tr('Done') : tr('Edit')}</button>;
/** List edit row: add from the symbols the quotes service collects, or go back to the default list. */
function ListEdit({ list, onChange }: { list: string[]; onChange: (l: string[] | null) => void }) {
  const { uni } = usePick(), rest = (uni?.coins ?? []).filter(c => !list.includes(c));
  return <div className="ledit">
    <select aria-label={tr('Add symbol')} value="" onChange={e => { if (e.target.value) onChange([...list, e.target.value]); }}><option value="">＋ {tr('Add symbol')}</option>{rest.map(c => <option key={c}>{c}</option>)}</select>
    <button onClick={() => onChange(null)}>{tr('Back to the default list')}</button><span className={uni ? 'm' : 'bad'}>{uni ? tr('Saved on this device') : tr('Could not get the list of symbols that can be added')}</span></div>;
}
export function Watch() {
  const { pick, set } = usePick(), [edit, setEdit] = useState(false);
  return <Card<Market> w={5} k={CYAN} title={tr('Watched symbols')} sub={`${tr('30 days')} `} panel="market" every={20_000} q={marketQuery(pick)} tools={<EditBtn on={edit} set={setEdit} />}>{d => {
    const list = pick.watch ?? d.watch.map(w => w.coin);      // the edited list if there is one (a second edit before the answer arrives keeps the first)
    return <>{d.watch.map((w, i) => {
      const [a, b] = extent(w.line.length ? w.line : [0, 1]), y = scale(a, b, 20, 2);
      return <div className={`r watch pick ${i ? '' : 'first'} ${w.coin === pick.coin ? 'sel' : ''} ${edit ? 'ed' : ''}`} key={w.coin} {...press(() => set({ coin: w.coin }))} aria-pressed={w.coin === pick.coin} title={tr('Show {coin} chart, order book and trades', { coin: w.coin })}><b>{w.coin}</b>
        <svg viewBox="0 0 96 22"><polyline points={poly(w.line.map((v, j): Pt => [j * 3, y(v)]))} fill="none" stroke={(w.chg ?? 0) < 0 ? RED : GREEN} strokeWidth={1.3} /></svg>
        <span className="n" title={srv(w.error)}>{w.error ? tr('unreadable') : price(w.px)}</span><span className={`n ${tone(w.chg)}`} style={{ textAlign: 'right' }}>{sg(w.chg, 2, '%')}</span>
        {edit && <button className="mini" aria-label={tr('Remove {coin}', { coin: w.coin })} onClick={e => { e.stopPropagation(); set({ watch: list.filter(c => c !== w.coin) }); }}>✕</button>}</div>;
    })}
    {d.watch.length === 0 && <div className="m">{tr('The list is empty. Add symbols under Edit')}</div>}
    {edit ? <ListEdit list={list} onChange={l => set({ watch: l })} /> : <div className="note">{tr('Click a symbol to switch the chart, order book and trades to it')}</div>}</>;
  }}</Card>;
}
export function Heat() {
  const { pick, set } = usePick(), [edit, setEdit] = useState(false);
  return <Card<Market> w={5} k={GREEN} title={tr('Moves today')} sub={`${tr('since 9 am')} `} panel="market" every={20_000} q={marketQuery(pick)} tools={<EditBtn on={edit} set={setEdit} />}>{d => {
    const list = pick.heat ?? d.heat.map(h => h.coin);
    return <><div className="heat">{d.heat.map(h =>
      <div key={h.coin} className={`pick ${h.coin === pick.coin ? 'sel' : ''}`} {...press(() => set({ coin: h.coin }))} aria-pressed={h.coin === pick.coin} title={tr('Show {coin} chart, order book and trades', { coin: h.coin })}
        style={{ background: h.chg == null ? '#10151d' : `color-mix(in srgb,${h.chg < 0 ? '#c0303b' : '#1d9a63'} ${Math.min(95, 18 + Math.abs(h.chg) * 16)}%,#10151d)` }}>{h.coin}
        {edit && <button className="mini x" aria-label={tr('Remove {coin}', { coin: h.coin })} onClick={e => { e.stopPropagation(); set({ heat: list.filter(c => c !== h.coin) }); }}>✕</button>}<span className="n" title={srv(h.error)}>{h.error ? tr('unreadable') : sg(h.chg, 2, '%')}</span></div>)}</div>
      {d.heat.length === 0 && <div className="m">{tr('The list is empty. Add symbols under Edit')}</div>}
      {edit ? <ListEdit list={list} onChange={l => set({ heat: l })} /> : <div className="note">{tr('Darker = moved more. Click to switch to that symbol')}</div>}</>;
  }}</Card>;
}
interface BookD { coin: string; venue: string; bids: [number, number][]; asks: [number, number][] }
export function Book() {
  const { pick } = usePick();
  return <Card<BookD> w={5} k={CYAN} title={`${pick.coin} ${tr('Order book')}`} sub={tr('every second')} panel="book" every={1_000} q={{ coin: pick.coin }}>{d => {
    if (!d.asks.length || !d.bids.length) return <div className="warn">{tr('One side of the order book is empty')}</div>;
    const all = [...d.asks, ...d.bids], m = Math.max(...all.map(x => x[1])), dec = decimals(all.map(x => x[0]));
    const wide = Math.max(...all.map(x => x[0].toFixed(dec).length)) + 1;      // price column width = the longest price (sub-$1 symbols have many digits)
    const row = (x: [number, number], c: string) => <div className="ob n" key={x[0]}><span>{x[0].toFixed(dec)}</span><i style={{ width: `${(x[1] / m) * 100}%`, background: c }} /><span className="m" style={{ textAlign: 'right' }}>{qty(x[1])}</span></div>;
    return <div style={{ ['--pw' as string]: `${wide}ch` }}>{[...d.asks].reverse().map(x => row(x, '#7a2b33'))}
      <div className="r n"><b>{((d.asks[0][0] + d.bids[0][0]) / 2).toFixed(dec + 1)}</b><span className="m">{tr('Spread')} {(d.asks[0][0] - d.bids[0][0]).toFixed(dec)}</span></div>{d.bids.map(x => row(x, '#1f7a55'))}
      <div className="note">{d.coin} · {venueKo(d.venue)} {tr('perpetual')}</div></div>;
  }}</Card>;
}
interface CandlesD { coin: string; venue: string; tf: string; candles: Candle[] }
interface MarksD { coin: string; trades: Trade[]; positions: Omit<Position, 'last_price' | 'unrealized_pct' | 'unrealized_usd'>[]; manual_error?: string }
/** Perpetual bars of the picked symbol (same exchange as the order book) + our trades in that symbol. The last bar is updated every second from the order-book mid. */
export function Chart() {
  const { pick, set, uni } = usePick(), q = { coin: pick.coin };
  const c = usePanel<CandlesD>('candles', 15_000, { ...q, tf: pick.tf }), m = usePanel<MarksD>('marks', 30_000, q), b = usePanel<BookD>('book', 1_000, q);
  // while the order-book query is failing, the last order book received is not used as the 'current price' — the big number and last bar go back to the received bars' close (12-24 review A3: a stalled mid kept overwriting new bars' closes)
  const own = !!c.data && !c.isPlaceholderData, bk = b.data && !b.isPlaceholderData && !b.isError && b.data.coin === pick.coin && b.data.asks.length && b.data.bids.length ? b.data : null;
  const mid = own && bk ? (bk.asks[0][0] + bk.bids[0][0]) / 2 : null;      // mixing in another symbol's value gives the bar a fake wick → only when both are the currently picked symbol
  const last = own ? c.data!.candles[c.data!.candles.length - 1] : undefined;
  const mk = m.data && m.data.coin === pick.coin ? m.data : null;      // markers for the currently picked symbol — right after a switch and while a new query fails, m.data holds the previous symbol's values (the drawing side filters by symbol)
  // unreadable markers must not look the same as 'never traded' (12-24 review A2). A query that failed without data goes back to 'loading' on every refetch, so also check whether it ever failed (so the text does not flicker)
  const mFail = m.isError || (m.errorUpdateCount > 0 && !mk);
  const held = useMemo(() => (m.data?.positions ?? []).map(p => ({ ...p, last_price: null, unrealized_pct: null, unrealized_usd: null })), [m.data]);
  const done = useMemo(() => m.data?.trades ?? [], [m.data]);
  const cDead = neverGot(c);      // while the new symbol's bars cannot be fetched, the previous symbol's dimmed chart and the error must not alternate (same root as L5)
  return <section className={`c chartbox${c.isPlaceholderData && !cDead ? ' wait' : ''}`} data-panel="candles" style={{ gridColumn: 'span 9', ['--k' as string]: VIOLET }}>
    <h2><span className="pickrow"><select aria-label={tr('Chart symbol')} value={pick.coin} onChange={e => set({ coin: e.target.value })}>{(uni?.coins ?? [pick.coin]).map(x => <option key={x}>{x}</option>)}</select>
      <b className="n">{price(mid ?? last?.c)}</b>{c.data && !cDead && <span className="m">{venueKo(c.data.venue)} {tr('perpetual')}</span>}</span>
      <small><Age at={c.dataUpdatedAt} every={15_000} /><span className="seg">{(uni?.tfs ?? [pick.tf]).map(t => <button key={t} className={t === pick.tf ? 'on' : ''} aria-pressed={t === pick.tf} onClick={() => set({ tf: t })}>{tfKo(t)}</button>)}</span></small></h2>
    {c.data && !cDead ? <CandleChart id={`${c.data.coin}|${c.data.tf}`} symbol={c.data.coin} candles={c.data.candles} trades={done} positions={held} selected={null} live={mid} tfSec={tfSec(c.data.tf)} />
      : <div className={c.isError || cDead ? 'bad' : 'm'}>{c.isError ? `${tr('Could not load')}: ${srv((c.error as Error).message)}` : cDead ? tr('Could not load — retrying…') : tr('Loading…')}</div>}
    <div className="note">{tr('The last bar is updated every second from the order-book mid, all bars are refetched every 15 seconds. Arrows and dots = entries and exits of the directional trades of our strategies and of manual orders')}{mk ? ` (${tr('{n} since 11/21', { n: mk.trades.length })})` : ''} — {tr('hedge legs are not drawn')}
      {(b.isError || neverGot(b)) && <span className="warn"> · {tr('Order book not arriving')} — {cDead ? tr('bars not arriving either') : c.isError ? tr('the last bar is the last value received (bars not arriving again either)') : tr('the last bar is also a value fetched every 15 seconds')}</span>}
      {mFail && <span className="bad" title={srv((m.error as Error | null)?.message)}> · {mk ? tr('Trade and holding markers could not be read again (previous value)') : tr('Trade and holding markers unreadable — no markers does not mean no trades or holdings')}</span>}
      {mk?.manual_error && <span className="warn"> · {tr('Manual order markers unreadable (strategy markers only)')}</span>}</div>
  </section>;
}
interface Reg { days: [number, number, number, number][]; threshold: number }
export const Regime = () => (
  <Card<Reg> w={8} k={GREEN} title={tr('Market regime · bitcoin')} sub={tr('90 days, split by rules')} panel="regime" every={300_000}>{d => {
    const n = d.days.length, x = scale(0, n, 0, 400), y = scale(...extent(d.days.map(r => r[1])), 98, 6), last = d.days[n - 1], cnt = (k: number) => d.days.filter(r => r[3] === k).length;
    return <><svg viewBox="0 0 400 122">{d.days.map((r, i) => <rect key={r[0]} x={x(i)} y={0} width={400 / n + 0.3} height={104} fill={r[3] > 0 ? GREEN : r[3] < 0 ? RED : '#46536a'} opacity={0.32} />)}
      <polyline points={poly(d.days.map((r, i): Pt => [x(i + 0.5), y(r[1])]))} fill="none" stroke={INK} strokeWidth={1.6} /><text x={0} y={119}>{tr('90 days ago')}</text><text x={400} y={119} textAnchor="end">{tr('Today')}</text></svg>
      <div className="three"><span className="ok">{tr('Up {n} days', { n: cnt(1) })}</span><span className="m">{tr('Sideways {n} days', { n: cnt(0) })}</span><span className="bad">{tr('Down {n} days', { n: cnt(-1) })}</span></div>
      <div className="note">{tr('Counted as a trend when the 20-day directional progress exceeds {th}. Now {now}', { th: d.threshold, now: last[2].toFixed(2) })}</div></>;
  }}</Card>
);
export const Sentiment = () => (
  <Card<{ value: number; label: string; note: string | null }> w={8} k={AMBER} title={tr('Sentiment gauge')} sub={tr('Fear & greed index, for reference')} panel="sentiment" every={600_000}>{d => {
    const p = (q: number, r = 110): Pt => [150 - r * Math.cos(q * Math.PI), 122 - r * Math.sin(q * Math.PI)], h = p(d.value / 100, 84);
    return <><svg viewBox="0 0 300 146" style={{ maxWidth: 300, margin: '0 auto' }}>{([[0, 0.25, RED], [0.25, 0.45, AMBER], [0.45, 0.55, '#5a6678'], [0.55, 0.75, '#8bbf4d'], [0.75, 1, GREEN]] as [number, number, string][]).map(a =>
      <path key={a[0]} d={`M${p(a[0] + 0.006)}A110 110 0 0 1 ${p(a[1] - 0.006)}`} fill="none" stroke={a[2]} strokeWidth={13} />)}
      <line x1={150} y1={122} x2={h[0]} y2={h[1]} stroke="#fff" strokeWidth={3} strokeLinecap="round" /><circle cx={150} cy={122} r={6} fill="#fff" />
      <text x={150} y={98} textAnchor="middle" style={{ fill: '#fff', fontSize: 34, fontWeight: 700 }}>{d.value}</text><text x={150} y={143} textAnchor="middle" style={{ fontSize: 13 }}>{srv(d.label)}</text></svg>
      <div className="note">{tr('Not used for trading. Buying on the first day of extreme fear lost money 13 times out of 17.')}</div></>;
  }}</Card>
);
// ── Decisions·orders ──
export interface Cond { what: string; v: number | null; line: number | null; side: number }
export interface WhyE { engine: string; label: string; stale: boolean; note: string | null; judged_at: string | null; judged_s: number | null; block: string | null; open: number; total: number; items: { who: string; met: number; n: number; conds: Cond[] }[] }
const mark = (s: number) => <b className={s === 0 ? 'bad' : 'ok'}>{s === 0 ? '✕' : s === 1 ? '▲' : s === -1 ? '▼' : '✓'}</b>;
export const Why = () => (
  <Card<{ engines: WhyE[] }> w={16} rows={3} k={VIOLET} title={tr('Entry conditions by strategy · why not buying')} sub={tr('Values actually compared in the last decision')} panel="why">{d => <><div className="why">{d.engines.map(e => <div key={e.engine} style={e.stale ? { opacity: 0.45 } : undefined}>
    <div className="whyh"><b>{srv(e.label)}</b><span className={e.note === 'stopped' ? 'bad' : 'm'}>{[srv(e.note), e.judged_at ? tr('decided {at}', { at: kst(e.judged_at) }) : e.note ? null : tr('No decision yet')].filter(Boolean).join(' · ')}</span></div>
    {e.block && <div className="warn">{tr('No new entries')}: {srv(e.block)}</div>}
    {e.items.length === 0 && <div className="m">{e.open > 0 ? tr('Holding, so entries are not checked') : tr('No values compared')}</div>}
    {e.items.slice(0, e.items[0]?.n > 3 ? 1 : 3).map(i => <div key={i.who}><div className="m">{srv(i.who)} <span className="n">{i.met}/{i.n}</span></div>{i.conds.map(c => <div className="cond" key={c.what}><span>{mark(c.side)} {srv(c.what)}</span><span className="n">{condValue(c.v)} <span className="m">/ {condValue(c.line)}</span></span></div>)}</div>)}
    {e.total > 3 && <div className="note">{tr('Only those closest to the conditions, of {n} symbols', { n: e.total })}</div>}</div>)}</div>
    <div className="note">{tr('Value / threshold. ▲ buy side, ▼ sell side, ✓ both met, ✕ not met. Some strategies skip later conditions when an earlier one fails.')}</div></>}</Card>
);
interface FlowD { n: number; orders: { engine: string; symbol: string; side: string; purpose: string; state: string; reason: string | null; decided_at: string; sent_at: string | null; filled_at: string | null; saved_at: string | null; trust: boolean }[]; lags: { engine: string; label: string; s: number }[] }
const OSTATE: Record<string, string> = { sending: msg('Sending'), accepted: msg('Accepted'), partial: msg('Partly filled'), filled: msg('Filled'), rejected: msg('Rejected'), not_sent: msg('Not sent'), canceled: msg('Cancelled'), unknown: msg('Result unknown') };
export const Flow = () => (
  <Card<FlowD> w={8} k={GREEN} title={tr('Order flow · processing time')} sub={<>{tr('decision → sent → filled → saved')}</>} panel="flow" every={10_000}>{d => <>
    {d.orders.length === 0 && <div className="m">{tr('No orders yet. From the first order, each step leaves a time.')}</div>}
    {d.orders.map((o, i) => <div className="ordr" key={i}><span><b>{o.symbol}</b> {o.purpose === 'close' ? tr('Exit') : o.purpose === 'open' ? tr('Entry') : o.purpose === 'undo' ? tr('Undo') : tr('Move')} {o.side === 'buy' ? tr('buy') : tr('sell')}</span><span className={!o.trust ? 'm' : o.state === 'filled' ? 'ok' : o.state === 'unknown' || o.state === 'rejected' ? 'bad' : 'warn'}>{o.trust ? (OSTATE[o.state] ? tr(OSTATE[o.state]) : o.state) : tr('Cannot verify')}</span>
      <span className="n m steps4">{[o.decided_at, o.sent_at, o.filled_at, o.saved_at].map((t, j) => <span key={j}>{t ? (j ? sg((Date.parse(t) - Date.parse(o.decided_at)) / 1000, 1, tr('s')) : kst(t)) : '—'}</span>)}</span></div>)}
    {d.lags.length > 0 ? d.lags.slice(0, 4).map(l => <Row key={l.engine} a={srv(l.label)} b={tr('{n}s', { n: l.s.toFixed(1) })} bar={(l.s / Math.max(20, d.lags[0].s)) * 100} cls={l.s > 20 ? 'warn' : ''} />) : <div className="note">{tr('Measured from the next bar close.')}</div>}
    <div className="note">{tr('Time from bar close until the decision finished, slowest first')}</div></>}</Card>
);
export function Tape() {
  const { pick } = usePick();
  return <Card<{ coin: string; venue: string; trades: [number, number, number, string][] }> w={8} k={AMBER} title={`${pick.coin} ${tr('Live fills')}`} sub={tr('Every 2 seconds, not used for trading')} panel="tape" every={2_000} q={{ coin: pick.coin }}>{d => {
    const buy = d.trades.filter(t => t[3] === 'buy').reduce((s, t) => s + t[2], 0), all = d.trades.reduce((s, t) => s + t[2], 0), dec = decimals(d.trades.map(t => t[1]));
    return d.trades.length === 0 ? <div className="m">{tr('No fills')}</div> : <><table><tbody>{[...d.trades].reverse().slice(0, 9).map((t, i) => <tr key={i}><td className="n m">{new Date(t[0] + 9 * 3_600_000).toISOString().slice(11, 19)}</td><td className="n">{t[1].toFixed(dec)}</td><td className="n m">{qty(t[2])}</td><td className={t[3] === 'buy' ? 'ok' : 'bad'}>{t[3] === 'buy' ? tr('buy') : tr('sell')}</td></tr>)}</tbody></table>
      <Row a={`${d.coin} · ${venueKo(d.venue)} ${tr('perpetual')} · ${tr('buys among the last {n}', { n: d.trades.length })}`} b={`${all ? Math.round((buy / all) * 100) : 0}%`} bar={all ? (buy / all) * 100 : 0} /></>;
  }}</Card>;
}
export const LeadLag = () => (
  <Card<{ lags: [number, number | null][]; n: number; need: number | null }> w={8} k={CYAN} title={tr('Lead · lag')} sub={tr('Bitcoin and ether 1-minute moves, not used for trading')} panel="leadlag" every={60_000}>{d => {
    if (d.need) return <div className="m">{tr('Collecting 1-minute bars ({n})', { n: d.n })}</div>;
    const ok = d.lags.filter((l): l is [number, number] => l[1] != null), best = ok.reduce((a, b) => (b[1] > a[1] ? b : a)), y = scale(-0.2, 1, 112, 6), x = (k: number) => 30 + (k + 5) * 33;
    return <><svg viewBox="0 0 400 136"><line x1={24} x2={396} y1={y(0)} y2={y(0)} stroke="#5a6678" />{ok.map(l => <g key={l[0]}><rect x={x(l[0])} width={26} y={Math.min(y(l[1]), y(0))} height={Math.max(1, Math.abs(y(l[1]) - y(0)))} rx={2} fill={l[0] === best[0] ? '#fff' : CYAN} opacity={l[0] === best[0] ? 1 : 0.55} /><text x={x(l[0]) + 13} y={130} textAnchor="middle">{l[0] === 0 ? tr('same minute') : tr('{n}m', { n: Math.abs(l[0]) })}</text></g>)}</svg>
      <div className="three"><span className="m">{tr('Ether first')}</span><span /><span className="m" style={{ textAlign: 'right' }}>{tr('Bitcoin first')}</span></div>
      <div className="note">{best[0] === 0 ? tr('They move together in the same minute (correlation {c}). Neither moves first.', { c: best[1].toFixed(2) }) : best[0] > 0 ? tr('Most alike when bitcoin leads by {n} min (correlation {c}).', { n: Math.abs(best[0]), c: best[1].toFixed(2) }) : tr('Most alike when ether leads by {n} min (correlation {c}).', { n: Math.abs(best[0]), c: best[1].toFixed(2) })} {tr('Last day: {n} minutes.', { n: d.n.toLocaleString() })}</div></>;
  }}</Card>
);
// ── Risk ──
interface RiskD { coin_max: number; coin_limit: number | null; engine_max: number; engine_limit: number | null; orders_limit: number | null; liq_nearest_pct: number | null; limits_error?: string; liq_error?: string; blocks: { at: string; engine: string; code: string | null; reason: string }[]; blocks_30d: number }
export const Risk = () => (
  <Card<RiskD> w={6} k={RED} title={tr('Risk limits')} sub={tr('Checked on every order')} panel="risk">{d => <>
    <Row a={tr('Money in a single coin')} b={`$${d.coin_max.toFixed(0)} / $${d.coin_limit?.toLocaleString() ?? '—'}`} bar={d.coin_limit ? (d.coin_max / d.coin_limit) * 100 : 0} />
    <Row a={tr('Positions held by a single strategy')} b={`${d.engine_max} / ${d.engine_limit ?? '—'}`} bar={d.engine_limit ? (d.engine_max / d.engine_limit) * 100 : 0} />
    <Row a={tr('1-minute order limit')} b={tr('{n} orders', { n: d.orders_limit ?? '—' })} />
    <Lost what={tr('Limits')} why={d.limits_error} /><Lost what={tr('Distance to liquidation')} why={d.liq_error} />
    <Row a={tr('Nearest liquidation')} b={d.liq_nearest_pct == null ? d.liq_error ? tr('unknown') : tr('No futures held') : `${d.liq_nearest_pct}%`} cls={d.liq_nearest_pct == null ? 'm' : d.liq_nearest_pct < 25 ? 'bad' : ''} />
    <Row a={tr('Entries blocked in 30 days')} b={tr('{n} entries', { n: d.blocks_30d })} />
    {d.blocks.slice(0, 2).map(b => <div className="note" key={b.at}>{kst(b.at)} · {b.engine} · {blockKo(b.code, b.reason)}</div>)}</>}</Card>
);
interface PosD { equity: { symbol: string; side: string; usd: number | null; pnl: number | null }[]; coin: { symbol: string; engine: string; usd: number }[]; share: Record<'equity' | 'coin' | 'cash', number | null>; unread?: string[]; noted?: string[] }
export const Positions = () => (
  <Card<PosD> w={6} k={GREEN} title={tr('Holdings and exposure')} panel="positions">{d => <>
    {d.unread?.map(x => <div className="bad" key={x}>{tr('Unreadable')}: {srv(x)}</div>)}{d.noted?.map(x => <div className="note" key={x}>{srv(x)}</div>)}
    {d.equity.length + d.coin.length === 0 ? !d.unread?.length && <div className="m">{tr('No holdings')}</div> : <table><tbody>
      {[...d.coin.map(p => ({ ...p, pnl: null as number | null })), ...d.equity].map((p, i) => <tr key={i}><td><b>{p.symbol}</b></td><td className="n">{p.usd == null ? tr('unknown') : `$${p.usd.toFixed(0)}`}</td><td className={`n ${tone(p.pnl)}`}>{sg(p.pnl)}</td></tr>)}</tbody></table>}
    {([[tr('US stocks'), d.share.equity], [tr('Coin'), d.share.coin], [tr('Cash'), d.share.cash]] as [string, number | null][]).map(r => <Row key={r[0]} a={r[0]} b={r[1] == null ? '—' : `${r[1].toFixed(0)}%`} bar={r[1] ?? 0} />)}</>}</Card>
);
export const Corr = () => (
  <Card<{ coins: string[]; m: number[][]; days: number }> w={6} k={BLUE} title={tr('Correlation between coins')} sub={tr('30 days of daily bars')} panel="corr" every={600_000}>{d => <svg viewBox="0 0 320 206">
    {d.m.map((r, i) => <g key={i}><text x={0} y={24 + i * 30} style={{ fontSize: 12 }}>{d.coins[i]}</text>{r.map((v, j) => <g key={j}><rect x={46 + j * 46} y={6 + i * 30} width={43} height={27} rx={3} fill={BLUE} opacity={0.08 + Math.max(0, v - 0.4) * 1.35} />
      <text x={67 + j * 46} y={24 + i * 30} textAnchor="middle" style={{ fill: INK }}>{v.toFixed(2)}</text></g>)}</g>)}
    {d.coins.map((c, j) => <text key={c} x={67 + j * 46} y={202} textAnchor="middle">{c}</text>)}</svg>}</Card>
);
export const Calendar = () => (
  <Card<{ events: { date: string; title: string; importance: string }[]; macro?: boolean; own_error?: string; macro_error?: string }> w={6} k={AMBER} title={tr('Calendar')} sub={tr('Next 2 weeks')} panel="calendar" every={600_000}>{d => <>
    <Lost what={tr('Saved events')} why={d.own_error} /><Lost what={tr('US economic releases')} why={d.macro_error} />
    {d.events.length === 0 && !d.own_error && <div className="m">{tr('No events registered')}</div>}
    {d.events.slice(0, 7).map((e, i) => <div className={`r ${i ? '' : 'first'}`} key={i} style={{ gridTemplateColumns: '48px minmax(0,1fr) auto' }}><span className="n m">{e.date.slice(5).replace('-', '/')}</span><span>{srv(e.title)}</span><span className={e.importance === 'high' ? 'bad' : 'm'}>{e.importance === 'high' ? tr('Important') : ''}</span></div>)}
    {d.macro === false && !d.macro_error && <div className="note warn">{tr('US economic releases have no dates at the source (FRED) yet — that does not mean there are no releases.')}</div>}
    <div className="note">{tr('For reference only; it does not block trading.')}</div></>}</Card>
);
// ── Results·verification ──
export interface PnlD { since: string; trades: [string, number][]; total: number; max_dd: number; pairs: { engine: string; symbol: string; at: string; paper: number; replay: number }[]; pairs_error?: string }
/** Step curve of the realised P&L since the start (also drawn on the Home card). */
export function PnlCurve({ d }: { d: Pick<PnlD, 'since' | 'trades'> }) {
  const c = cumulate(d.trades), t0 = Date.parse(d.since), t1 = Date.now(), [lo, hi] = extent([0, ...c.map(p => p[1])]), x = scale(t0, t1, 44, 552), y = scale(lo, hi || 1, 172, 10);
  const path = steps(c, x, y, t0, t1);
  return <svg className="big" viewBox="0 0 560 200">{[lo, 0, hi].filter((v, i, s) => s.indexOf(v) === i).map(v => <g key={v}><line x1={44} x2={556} y1={y(v)} y2={y(v)} stroke="#1c2430" /><text x={0} y={y(v) + 4}>{sg(v, 0)}</text></g>)}
    <path d={`${path}V${y(0)}Z`} fill={GREEN} opacity={0.1} /><path d={path} fill="none" stroke={GREEN} strokeWidth={2} /><text x={44} y={196}>{day(d.since)}</text><text x={552} y={196} textAnchor="end">{tr('Now')}</text></svg>;
}
export const Pnl = () => (
  <Card<PnlD> w={8} k={GREEN} title={tr('Realised P&L')} sub={tr('Coins, interest excluded')} panel="pnl" every={30_000}>{d => {
    const a = d.pairs.reduce((s, p) => s + p.paper, 0), b = d.pairs.reduce((s, p) => s + p.replay, 0);
    return <><PnlCurve d={d} />
      <div className="three"><span className="m">{tr('P&L')} <b className={`n ${tone(d.total)}`}>{sg(d.total)}</b></span><span className="m">{tr('Max drawdown')} <b className="n bad">{sg(d.max_dd)}</b></span><span className="m">{tr('Trades')} <b className="n">{d.trades.length}</b></span></div>
      {d.pairs_error ? <Lost what={tr('Trades matched with the backtest')} why={d.pairs_error} /> : <Row a={tr('{n} matched with the backtest', { n: d.pairs.length })} b={<>{tr('Paper')} <span className={tone(a)}>{sg(a)}</span> · {tr('Backtesting')} <span className={tone(b)}>{sg(b)}</span></>} />}
      <div className="note">{tr('Compared with a recalculation of the same trades at the same amount.')}</div></>;
  }}</Card>
);
interface McD { n: number; need?: number; paths: number; lo: number[]; mid: number[]; hi: number[]; some: number[][]; loss_pct: number }
export const MonteCarlo = () => (
  <Card<McD> w={8} k={AMBER} title={tr('Monte Carlo')} sub={tr('Past trades resampled 1,000 times')} panel="montecarlo" every={300_000}>{d => {
    if (d.need) return <div className="m">{tr('{n} trades. Calculated from {need} trades.', { n: d.n, need: d.need })}</div>;
    const [a, b] = extent([...d.some.flat(), ...d.lo, ...d.hi]), x = scale(0, d.n, 44, 432), y = scale(a, b, 172, 8);
    return <><svg className="big" viewBox="0 0 560 200">{d.some.map((p, i) => <polyline key={i} points={poly(p.map((v, j): Pt => [x(j), y(v)]))} fill="none" stroke={BLUE} strokeWidth={0.7} opacity={0.3} />)}
      <line x1={44} x2={432} y1={y(0)} y2={y(0)} stroke="#5a6678" strokeDasharray="4 4" /><text x={0} y={y(0) + 4}>$0</text>
      {([[d.lo, RED, tr('Worst 5%')], [d.mid, AMBER, tr('Middle')], [d.hi, GREEN, tr('Best 5%')]] as [number[], string, string][]).map(([p, c, t]) => <g key={t}><polyline points={poly(p.map((v, j): Pt => [x(j), y(v)]))} fill="none" stroke={c} strokeWidth={2.2} /><text x={438} y={y(p[d.n]) + 4} style={{ fill: c }}>{t} {sg(p[d.n], 0)}</text></g>)}
      <text x={44} y={196}>{tr('Now')}</text><text x={432} y={196} textAnchor="end">{tr('Next {n} trades', { n: d.n })}</text></svg>
      <Row a={tr('Chance of ending at a loss')} b={`${d.loss_pct}%`} cls="warn" /><div className="note">{tr('A rough value from {n} trades. A few large trades dominate it.', { n: d.n })}</div></>;
  }}</Card>
);
export const Checklist = () => (
  <Card<{ engine?: string; items: { text: string; ok: boolean | null; detail: string | null }[] }> w={8} k={AMBER} title={tr('Pre-live checklist')} panel="checklist" every={60_000}>{d => <>
    {d.engine && <div className="m">{tr('Engine: {name}', { name: d.engine })}</div>}
    {d.items.map(i => <Row key={i.text} a={<><b className={i.ok ? 'ok' : i.ok === false ? 'bad' : 'm'}>{i.ok ? '✓' : i.ok === false ? '✕' : '–'}</b>&nbsp; {srv(i.text)}</>} b={i.detail && /^\d{4}-/.test(i.detail) ? tr('checked {at}', { at: kst(i.detail) }) : srv(i.detail) ?? ''} cls="m" />)}
    <div className="lock">{tr('Live approval · locked (conditions left: {n}', { n: d.items.filter(i => !i.ok).length })}{d.items.some(i => i.ok == null) ? ` · ${tr('unknown among them: {n}', { n: d.items.filter(i => i.ok == null).length })}` : ''})</div><div className="note">{tr('It cannot be opened before a live connection is built.')}</div></>}</Card>
);
export type Item = { text: string; ok: boolean | null; detail: string };
/** Safeguards (M100.2) — the server reads files and the ledger every 30 seconds and decides. Order: broken → unknown → kept. */
export const Safety = () => (
  <Card<{ items: Item[] }> w={8} k={GREEN} title={tr('Safeguards')} sub={tr('Result of the latest check')} panel="safety" every={30_000}>{d => <>
    {[...d.items].sort((a, b) => rank(a) - rank(b)).map(i => <div className="al" key={i.text}><b className={i.ok ? 'ok' : i.ok === false ? 'bad' : 'warn'}>{i.ok ? `✓ ${tr('kept')}` : i.ok === false ? `✕ ${tr('broken')}` : `? ${tr('unknown')}`}</b> <b>{srv(i.text)}</b><div className="m">{srv(i.detail)}</div></div>)}</>}</Card>
);
const rank = (i: Item) => (i.ok === false ? 0 : i.ok == null ? 1 : 2);
interface BriefD { at: string | null; totals: Record<string, { pnl: number; n: number }> | null; summary: string | null; error: string | null; odd: string[]; look?: string[]; watch?: string[]; skip?: string[] }
/** Morning briefing (daily 07:00) — exactly what was written at that time. The current state is in the 'Safeguards' panel. */
export const Brief = () => (
  <Card<BriefD> w={8} k={AMBER} title={tr('Morning briefing')} sub={tr('Daily 07:00')} panel="brief" every={60_000}>{d => !d.at ? <div className="m">{tr('No briefing made yet.')}</div> : <>
    <div className="m">{tr('Written {at}', { at: kst(d.at) })}{Date.now() - Date.parse(d.at) > 26 * 36e5 && <b className="warn"> · {tr('{n} days old, none made since', { n: Math.floor((Date.now() - Date.parse(d.at)) / 864e5) })}</b>}</div>
    <div style={{ display: 'grid', gridTemplateColumns: 'repeat(3,1fr)', textAlign: 'center' }}>{[['d1', tr('1 day')], ['d7', tr('7 days')], ['d30', tr('30 days')]].map(([k, t]) => <span className="m" key={k}>{t}<br /><b className={`n ${tone(d.totals?.[k]?.pnl)}`} style={{ fontSize: 18 }}>{d.totals?.[k] ? sg(d.totals[k].pnl) : '—'}</b><br />{d.totals?.[k] && tr('{n} trades', { n: d.totals[k].n })}</span>)}</div>
    {d.look ? ([[tr('To look at'), d.look, 'bad'], [tr('To watch'), d.watch ?? [], 'warn']] as [string, string[], string][]).map(([t, v, c]) => <div className="al" key={t}><b className={v.length ? c : 'm'}>{t} {v.length ? v.length : tr('none')}</b>{v.map(x => <div className="m" key={x}>{srv(x)}</div>)}</div>) : null}
    {d.skip && <div className="m">{tr('{n} to skip — safeguards kept', { n: d.skip.length })}</div>}
    {d.summary && <div className="note" translate="no" style={{ whiteSpace: 'pre-wrap' }}>{d.summary.replace(/\*\*/g, '')}</div>}
    {d.odd.length > 0 && <div className="warn">{tr('{nums} in the summary — numbers not in the data at the time', { nums: d.odd.join(' · ') })}</div>}
    {d.error ? <div className="m">{tr('Text summary not received')} · {srv(d.error)}</div> : !d.summary && <div className="m">{tr('No text summary')}</div>}</>}</Card>
);
interface UpD { z: number; bin: number; bins: { lo: number | null; hi: number | null; n: number; up: number | null }[]; days: number; up: number | null }
export const UpProb = () => (
  <Card<UpD> w={8} k={BLUE} title={tr('Chance of a rise · bitcoin tomorrow')} sub={tr('Past statistics, not used for trading')} panel="upprob" every={600_000}>{d => {
    const y = scale(30, 70, 122, 8), w = 360 / d.bins.length;
    return <><svg viewBox="0 0 400 142"><line x1={34} x2={396} y1={y(50)} y2={y(50)} stroke="#5a6678" strokeDasharray="4 4" /><text x={0} y={y(50) + 4}>50%</text>
      {d.bins.map((b, i) => b.up == null ? null : <g key={i}><rect x={36 + i * w} width={w - 4} y={Math.min(y(b.up), y(50))} height={Math.max(1, Math.abs(y(b.up) - y(50)))} fill={i === d.bin ? '#fff' : BLUE} opacity={i === d.bin ? 1 : 0.7} /><text x={36 + i * w + (w - 4) / 2} y={y(b.up) + (b.up > 50 ? -5 : 13)} textAnchor="middle">{Math.round(b.up)}</text></g>)}
      <text x={36} y={138}>{tr('Big down days')}</text><text x={396} y={138} textAnchor="end">{tr('Big up days')}</text></svg>
      <Row a={tr('Next-day rise rate from the current position')} b={`${d.up ?? '—'}%`} /><div className="note">{tr('Result of the {n} days like today out of {days} days.', { days: d.days.toLocaleString(), n: d.bins[d.bin].n })} {Math.abs((d.up ?? 50) - 50) < 5 ? tr('Close to fifty-fifty, so no predictive power.') : ''}</div></>;
  }}</Card>
);
// ── Records ──
const JUDGE: Record<string, string> = { live_judge: msg('Coin basic'), live_judge_pos: msg('Plus holding info'), live_judge_sns: msg('Plus Bluesky posts'), live_judge_us: msg('US stocks') };
/** The four fixed ledgers have a name; the ledger of an instruction file is called like the file. */
const judgeName = (e: string) => (JUDGE[e] ? tr(JUDGE[e]) : e.replace(/^live_judge_file_/, ''));
interface LlmD { judges: { engine: string; n?: number; pnl?: number; error?: string; fresh?: boolean; failed?: boolean; reasons?: number; odd?: number; odd_error?: string; open?: { coin: string; side: string; entry_px: number; confidence: number | null; reason: string; odd?: string[] | null } | null }[] }
export const Llm = () => (
  <Card<LlmD> w={8} k={VIOLET} title={tr('LLM decisions')} sub={tr('Virtual ledger, last 90 days')} panel="llm" every={60_000}>{d => <>
    {d.judges.map(j => <Row key={j.engine} a={<><Link to={`/engines/${j.engine}`} title={tr('See the data seen at each decision')}>{judgeName(j.engine)} ›</Link> <span className="m">{j.error ? '' : tr('{n} trades', { n: `${j.n}` })}</span>{j.failed && <span className="warn"> {tr('Last decision failed')}</span>}</>} b={j.error ? `${tr('unreadable')} · ${srv(j.error)}` : sg(j.pnl)} cls={j.error ? 'warn' : tone(j.pnl)} />)}
    {d.judges.filter(j => j.open).slice(0, 1).map(j => <div className="al" key={j.engine}><b className="vi">{judgeName(j.engine)} {tr('holding')} · {j.open!.coin} {j.open!.side === 'short' ? tr('short') : tr('long')} {price(j.open!.entry_px)}{j.open!.confidence != null && ` · ${tr('confidence')} ${j.open!.confidence}`}</b><div className="m" translate="no">{j.open!.reason}</div>
      {!!j.open!.odd?.length && <div className="warn">{tr('{nums} in this reason — numbers not found in the data given at the time', { nums: j.open!.odd.join(' · ') })}</div>}</div>)}
    {d.judges.some(j => j.reasons) && <div className="m" title={tr('Numbers written in decision reasons are compared with the data given at the time. Change rates and stop prices computable from the bars count as matching. Prices the model estimated are included too. Numbers that matched by chance drop out, so invented numbers may be more than this.')}>
      {tr('Reasons with unsupported numbers')} {d.judges.filter(j => j.reasons).map(j => `${judgeName(j.engine)} ${j.odd}/${j.reasons}`).join(' · ')}</div>}
    {d.judges.some(j => !j.error && j.reasons == null) && <div className="warn" title={d.judges.map(j => srv(j.odd_error)).filter(Boolean).join(' · ')}>{tr('Could not check the numbers in reasons')} · {d.judges.filter(j => !j.error && j.reasons == null).map(j => judgeName(j.engine)).join(' · ')}</div>}</>}</Card>
);
export interface JourD { trades: { at: string; label: string; symbol: string; side: string; reason: string | null; pnl: number }[] }
export const Journal = () => (
  <Card<JourD> w={8} k={BLUE} title={tr('Trade journal')} sub={tr('Recorded automatically, KST')} panel="journal" every={30_000}>{d => d.trades.length === 0 ? <div className="m">{tr('No trades')}</div> :
    <div className="tscroll"><table><tbody>{d.trades.slice(0, 8).map((t, i) => <tr key={i}><td className="n m">{kst(t.at)}</td><td style={{ textAlign: 'left', whiteSpace: 'normal' }}>{t.label.includes(t.symbol) ? srv(t.label) : `${srv(t.label)} ${t.symbol}`} <span className="vi">{t.side === 'short' ? tr('short') : t.side === 'long' ? tr('long') : ''}</span></td>
      <td><span className={`tag ${tone(t.pnl)}`}>{reasonKo(t.reason)}</span></td><td className={`n ${tone(t.pnl)}`}>{sg(t.pnl)}</td></tr>)}</tbody></table></div>}</Card>
);
export const SysLog = () => (
  <Card<{ rows: { at: string; who: string; level: string; text: string; n: number }[] }> w={24} k={CYAN} title={tr('System log')} sub={tr('Recent')} panel="syslog">{d => <div className="log">{d.rows.map((r, i) =>
    <div key={i}><span className="n m">{kst(r.at)}</span><span style={{ color: r.level === 'error' || r.level === 'critical' ? RED : CYAN }}>{srv(r.who)}</span><span>{srv(r.text)}{r.n > 1 && <span className="m"> · {tr('{n} times', { n: r.n })}</span>}</span></div>)}</div>}</Card>
);
interface DayD { closed: number; opened: number; pnl: number; interest: number; blocked: number; notes: { at: string; engine: string; text: string }[] }
export const Daily = () => (
  <Card<DayD> w={8} k={VIOLET} title={tr('Daily report · alerts')} sub={tr('Last 24 hours')} panel="daily">{d => <>
    <div style={{ display: 'grid', gridTemplateColumns: 'repeat(4,1fr)', textAlign: 'center' }}>{([[tr('Entry · exit'), `${d.opened} · ${d.closed}`], [tr('P&L'), sg(d.pnl)], [tr('Blocked'), d.blocked], [tr('Interest'), sg(d.interest)]] as [string, string | number][]).map(a => <span className="m" key={a[0]}>{a[0]}<br /><b className="n" style={{ fontSize: 18, color: INK }}>{a[1]}</b></span>)}</div>
    {d.notes.length === 0 ? <div className="note">{tr('No alerts from strategies.')}</div> : d.notes.map((n, i) => <div className="al" key={i}><b className="vi">{kst(n.at)} · {n.engine}</b><div>{srv(n.text)}</div></div>)}</>}</Card>
);
export const Programs = () => (
  <Card<{ programs: { name: string; ok: boolean | null; detail: string }[] }> w={16} k={CYAN} title={tr('Working programs')} panel="programs">{d => <div className="ag two">{d.programs.map(p => <div key={p.name}><b><span style={{ color: p.ok ? GREEN : p.ok === false ? RED : MUTE }}>●</span> {srv(p.name)}</b>{srv(p.detail)}</div>)}</div>}</Card>
);
/** Sessions — stock and Europe bands computed from the clock; bars = how much bitcoin moved on average at that hour. */
export function Sessions() {
  const q = usePanel<{ hours: (number | null)[]; n: number }>('hours', 600_000), hr = q.data, top = Math.max(0.01, ...(hr?.hours ?? []).map(v => v ?? 0));
  const now = new Date(), h = ((now.getUTCHours() + 9) % 24) + now.getUTCMinutes() / 60, us = usSession(now);
  const S: [string, number, number, string][] = [[tr('Korea · Japan'), 9, 15.5, CYAN], [tr('Europe'), 17 - (us[0] < 23 ? 1 : 0), 25.5 - (us[0] < 23 ? 1 : 0), VIOLET], [tr('US'), us[0], us[1], AMBER]];
  const on = (a: number, b: number) => (h >= a && h < b) || h + 24 < b;
  return <section className="c" style={{ gridColumn: 'span 8', ['--k' as string]: VIOLET }}><h2>{tr('Trading sessions')}<small>{tr('KST')}</small></h2><svg viewBox={`0 0 400 ${hr ? 152 : 100}`}>
    {hr?.hours.map((v, i) => v != null && <rect key={`h${i}`} x={(i / 24) * 400 + 1.5} width={13.6} y={146 - (v / top) * 40} height={(v / top) * 40} rx={2} fill={BLUE} opacity={i === Math.floor(h) ? 1 : 0.5} />)}
    {S.map((s, i) => (s[2] <= 24 ? [[s[1], s[2]]] : [[s[1], 24], [0, s[2] - 24]]).map(([a, b], j) => <rect key={`${i}${j}`} x={(a / 24) * 400} width={((b - a) / 24) * 400} y={8 + i * 22} height={13} rx={4} fill={s[3]} opacity={on(s[1], s[2]) ? 1 : 0.4} />))}
    <line x1={(h / 24) * 400} x2={(h / 24) * 400} y1={0} y2={78} stroke="#fff" strokeWidth={1.5} />{[0, 6, 12, 18].map(v => <text key={v} x={(v / 24) * 400} y={96}>{tr('{v}:00', { v })}</text>)}</svg>
    <div className="three">{S.map(s => <span key={s[0]} style={{ color: s[3] }}>{s[0]} {on(s[1], s[2]) ? `· ${tr('open')}` : ''}</span>)}</div><div className="note">{tr('Weekdays; market holidays are not reflected.')}{!hr && (q.isError || neverGot(q)) && <span className="bad"> {tr('Hourly move bars could not be loaded — retrying')}</span>}{hr && ` ${tr('The bars below are the average hourly move of bitcoin (30 days, largest {top}%).', { top: top.toFixed(2) })}`}</div></section>;
}
