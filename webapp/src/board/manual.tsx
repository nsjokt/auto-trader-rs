import { useEffect, useState } from 'react';
import { store } from '../lib/storage';
import { useQueryClient } from '@tanstack/react-query';
import { bodyOf, TOKEN_KEY } from '../api';
import Lost from '../components/Lost';
import { stopText } from '../chart/model';
import { kst } from '../lib/time';
import { orderRoom, price, reasonKo, sg, tone } from './lib';
import { BLUE, Card, Row, usePick } from './ui';
import Modal from '../components/Modal';
import { srv, t } from '../i18n';

/** Manual paper order (M91 step 3) — virtual wallet, separate from the strategies. The screen sends only a one-line request; fills and stops are done by the Rust engine (dashboard/board.py manual). */
interface Pos { id: string; symbol: string; side: string; entry_price: number; stop: number; size_usd: number; unrealized_usd: number | null; last_price?: number | null; error?: string; price_error?: string }
interface Req { id: string; kind: string; coin: string | null; side: string | null; usd: number | null; state: string; reason: string | null; created_at: number }
interface ManualD { start: number | null; coins: string[]; min_usd: Record<string, number>; engine: { state: string | null; fault: string | null; stale: boolean; block: string | null; no_px_s: number | null; error?: string }; cash: number | null; realized: number; spec_error?: string; cash_error?: string;
  positions: Pos[]; requests: Req[]; trades: { at: string; symbol: string; side: string | null; reason: string | null; pnl: number }[] }
type Ask = { kind: 'open'; coin: string; side: 'long' | 'short'; usd: number; stop_pct: number } | { kind: 'close'; position_id: string; text: string };
const ko = (s: string | null) => (s === 'short' ? t('short') : t('long'));

/** Confirm again. The request id is set once when the dialog opens → a double click, or a second click after a slow answer, still goes in only once. */
function Confirm({ ask, onClose }: { ask: Ask; onClose: () => void }) {
  const qc = useQueryClient(), [id] = useState(() => `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 12)}`);
  const [token, setToken] = useState(() => store.getItem(TOKEN_KEY) ?? ''), [msg, setMsg] = useState(''), [busy, setBusy] = useState(false);
  const run = async () => {
    setBusy(true);
    try {
      const { text: _t, ...body } = { text: '', ...ask };
      const r = await fetch('/api/v2/board/manual/order', { method: 'POST', headers: { 'Content-Type': 'application/json', ...(token ? { Authorization: `Bearer ${token}` } : {}) }, body: JSON.stringify({ ...body, id }) });
      const b = await bodyOf(r);
      if (r.status === 401) { setMsg(t('Control token does not match')); return; }
      if (!r.ok || !b.ok) { setMsg(`${t('Not accepted')}: ${srv(b.error) ?? r.status}`); return; }
      if (token) store.setItem(TOKEN_KEY, token);
      qc.invalidateQueries({ queryKey: ['board', 'manual'] });
      onClose();
    } catch { setMsg(t('Connection failed. Clicking again still places the same order only once')); } finally { setBusy(false); }
  };
  return <Modal title={ask.kind === 'open' ? t('Place a {coin} {side} ${usd} paper order?', { coin: ask.coin, side: ko(ask.side), usd: ask.usd }) : t('Close the {what} holding now?', { what: ask.text })} onClose={onClose}>
    <span className="muted">{ask.kind === 'open' ? t('Fills at market right away. Closes automatically if the price moves {pct}% against the fill price. It is a virtual wallet, so no real money is used.', { pct: Number((ask.stop_pct * 100).toFixed(4)) }) : t('Closes at market right away.')}</span>
    <input type="password" placeholder={t('Control token')} value={token} onChange={e => setToken(e.target.value)} />{msg && <span className="down">{msg}</span>}
    <span style={{ display: 'flex', gap: 8, justifyContent: 'flex-end' }}><button onClick={onClose}>{t('Cancel')}</button><button className="on" disabled={busy} onClick={run}>{ask.kind === 'open' ? t('Place order') : t('Close')}</button></span></Modal>;
}

function Body({ d }: { d: ManualD }) {
  const focus = usePick().pick.coin, [picked, setCoin] = useState(focus);
  useEffect(() => { if (d.coins.includes(focus)) setCoin(focus); }, [focus]);      // eslint-disable-line react-hooks/exhaustive-deps — follows the symbol picked on the Board. If that symbol cannot be ordered the form keeps its own symbol (it used to switch to the first in the list, 12-24 review L4) — the confirm dialog restates what is being ordered
  const coin = d.coins.includes(picked) ? picked : d.coins[0] ?? '', [side, setSide] = useState<'long' | 'short'>('long'), [usd, setUsd] = useState('50'), [stop, setStop] = useState('3'), [ask, setAsk] = useState<Ask | null>(null);
  const u = Number(usd), s = Number(stop), down = d.engine.stale || !['running', 'covering'].includes(d.engine.state ?? ''), stuck = d.engine.fault ?? d.engine.block;
  // if the engine stops nothing can be done. When an error blocks only new orders, closing still works (the engine keeps exiting)
  const off = d.engine.error ? t('Order engine state unknown ({err})', { err: d.engine.error }) : down ? (d.positions.length ? t('The order engine is not running. Stop monitoring of open positions is halted too') : t('The order engine is not running')) : stuck ? `${t('New orders are blocked')}: ${srv(stuck)}` : null;
  const min = d.min_usd?.[coin] ?? 5, room = orderRoom(d.cash ?? 0);      // 0.5% = fee share (same line as the engine)
  const bad = !coin ? t('No symbol') : d.cash == null ? t('Cash available is unknown, so no order can be placed') : room < min ? t('{coin} needs ${min} or more, but right now only up to ${room} can be ordered (99.5% of cash available, the rest is the fee share)', { coin, min, room: room.toFixed(2) }) : !(u >= min) ? t('{coin} needs ${min} or more', { coin, min }) : u > room ? t('Up to ${room} right now (99.5% of cash available, the rest is the fee share)', { room: room.toFixed(2) }) : !(s >= 0.1 && s <= 50) ? t('Stop width is 0.1~50%') : null;
  return <>
    <Lost what={t('Orderable symbols')} why={d.spec_error} /><Lost what={t('Wallet balance')} why={d.cash_error} />
    <Row a={t('Cash available')} b={d.cash == null ? '—' : `$${d.cash.toFixed(2)}`} /><Row a={t('Realised P&L (start ${start})', { start: d.start ?? '—' })} b={sg(d.realized)} cls={tone(d.realized)} />
    {d.positions.map(p => <div className="r mpos" key={p.id}><span><b>{p.symbol}</b> {ko(p.side)} ${p.size_usd.toFixed(0)} <span className="m n">{t('Entry')} {price(p.entry_price)} · {t('Stop')} {price(p.stop)} {stopText(p, p.stop, p.last_price) && <span title={t('Before fees and funding')}>({stopText(p, p.stop, p.last_price)})</span>}</span></span>
      <span className={`n ${tone(p.unrealized_usd)}`} title={srv(p.error ?? p.price_error)}>{p.error ? t('Record unreadable') : p.price_error ? t('Current price unknown') : sg(p.unrealized_usd)}</span>
      <button disabled={down} onClick={() => setAsk({ kind: 'close', position_id: p.id, text: `${p.symbol} ${ko(p.side)}` })}>{t('Close')}</button></div>)}
    <div className="mform">
      <select aria-label={t('Symbol')} value={coin} onChange={e => setCoin(e.target.value)}>{d.coins.map(c => <option key={c}>{c}</option>)}</select>
      <span className="seg">{(['long', 'short'] as const).map(x => <button key={x} className={side === x ? 'on' : ''} onClick={() => setSide(x)}>{ko(x)}</button>)}</span>
      <label>{t('Amount')} $<input aria-label={t('Amount (dollars)')} inputMode="decimal" value={usd} onChange={e => setUsd(e.target.value)} /></label>
      <label>{t('Stop')} %<input aria-label={t('Stop width (%)')} inputMode="decimal" value={stop} onChange={e => setStop(e.target.value)} /></label>
      <button className="on" disabled={!!off || !!bad} onClick={() => setAsk({ kind: 'open', coin, side, usd: u, stop_pct: s / 100 })}>{t('Order')}</button></div>
    {!down && (d.engine.no_px_s ?? 0) >= 30 && <div className="bad" style={{ fontSize: 12 }}>{t('No quotes or order book for open symbols for {m}m {s}s. Open positions without a price have no working stop meanwhile', { m: Math.floor(d.engine.no_px_s! / 60), s: d.engine.no_px_s! % 60 })}</div>}
    {(off || bad) && <div className={off ? 'bad' : 'warn'} style={{ fontSize: 12 }}>{off ?? bad}</div>}
    {d.requests.slice(0, 3).map(r => <div className="note" key={r.id}>{kst(new Date(r.created_at * 1000).toISOString())} · {r.kind === 'close' ? t('Close') : `${r.coin} ${ko(r.side)} $${r.usd}`} · <span className={r.state === 'rejected' || r.state === 'stale' ? 'bad' : r.state === 'done' ? 'ok' : 'warn'}>{r.state === 'done' ? t('Processed') : r.state === 'rejected' ? t('Rejected') : r.state === 'stale' ? t('No answer') : t('Processing')}</span>{r.reason && ` — ${srv(r.reason)}`}</div>)}
    {d.trades.slice(0, 2).map((t, i) => <div className="note" key={i}>{kst(t.at)} · {t.symbol} {ko(t.side)} {reasonKo(t.reason)} <span className={`n ${tone(t.pnl)}`}>{sg(t.pnl)}</span></div>)}
    <div className="note">{t('Paper orders. Perpetual futures at 1x, never mixed with strategy capital, limits or results.')}</div>
    {ask && <Confirm ask={ask} onClose={() => setAsk(null)} />}</>;
}

export const Manual = () => <Card<ManualD> w={8} k={BLUE} title={t('Manual paper order')} sub={t('Virtual wallet, stop required')} panel="manual" every={4_000}>{d => <Body d={d} />}</Card>;
