// /app/chart 3d, the four extras — 🔔 price alerts · 📊 strategy overlay · ⚡tick · 🔍 magnifier · compare line. ChartPage calls only the hook points.
import { MutableRefObject, useEffect, useRef, useState } from 'react';
import { Bar, dateOnlyBars, isBotOrder, okOrThrow, utcSec, kstShort } from './model';
import { pnlClass, signed } from '../lib/format';
import { dayOnly } from '../lib/time';
import { t as tr } from '../i18n';
import BenchLine, { type Bench } from '../components/BenchLine';
import { alertDir, cmpSeries, dropLines, onBars, PLine, normTrade, roundAlert, srView, SrTrade, tfMs, tickBar } from './extras';

/* eslint-disable @typescript-eslint/no-explicit-any */
import { chartData } from './data';

export interface ExtrasCtx {
  V: MutableRefObject<any>; bars: MutableRefObject<Bar[]>; sel: MutableRefObject<string>;
  barsKey: MutableRefObject<string>;        // selection key of the bars on the chart (mode|strategy|symbol|exchange|interval) — if the new selection's bars fail, the previous selection's stay
  mode: 'strategy' | 'free'; strat: string; coin: string; coins: string[]; ex: string; interval: string; split: boolean;
  reload: () => void;                       // reload live bars (after turning off backtest or tick)
  symbol: () => string;      // current symbol's name (save key for drawn lines) — '' if this symbol's live bars have never been received
  rplCut: () => { cur: number; f: number } | null;      // during replay: how far trades are shown (end of the cursor bar) and the window's left edge
  setStatus: (s: string) => void;
}

export function useExtras(c: ExtrasCtx) {
  const { V, bars } = c;
  const key = `${c.mode}|${c.strat}|${c.coin}|${c.ex}`;

  // ── 🔔 Price alerts (saved on the server → the scheduler's pricealert job compares with the current price every 5 minutes → Discord.) ──
  const [alerts, setAlerts] = useState<any[]>([]);
  const [alertErr, setAlertErr] = useState('');      // save/delete failure — the status text is overwritten by the next bar refresh, so it stays in the side panel (12-24 review round 3 P4·O4)
  const [readErr, setReadErr] = useState('');        // read failures get their own slot — sharing one slot let a 🔔 failure message cover 'Could not read', making an empty list look real (batch 3 review round 1 A-4)
  const alertLines = useRef<PLine[]>([]);
  const alertList = useRef<any[]>([]);      // accepted list — lines are redrawn from it when new bars arrive (even if that read fails)
  // read request number · accepted number. Answers older than the accepted one are dropped — a late old answer revived deleted alerts and removed one just added (12-25 review round 5 I-1).
  // do not change this to 'accept only the latest request': if the last read fails, earlier successes would be dropped too
  const alertReq = useRef(0), alertOk = useRef(0);
  const clearAlerts = () => { dropLines(alertLines.current); alertLines.current = []; alertList.current = []; setAlerts([]); setAlertErr(''); setReadErr(''); };
  // are the chart's bars for the selected symbol and exchange (bars differing only by interval share a price scale)? If not, the price scale and close are the previous symbol's
  const barsMine = () => c.barsKey.current.startsWith(keyRef.current + '|');
  const drawAlerts = () => {
    dropLines(alertLines.current); alertLines.current = [];
    if (!V.current || !barsMine()) return;      // no new symbol's alert lines on the previous symbol's bars (round 5 I-2) — loadAlerts redraws when new bars arrive
    const ser = V.current.priceSeries();
    alertLines.current = alertList.current.map((a: any): PLine => [ser, ser.createPriceLine({ price: a.price, color: '#ff1744', lineWidth: 1, lineStyle: 1, axisLabelVisible: true, title: '🔔' + (a.dir === 'above' ? '▲' : '▼') })]);
  };
  const loadAlerts = () => {
    drawAlerts();      // also called right after new bars — even if the read below fails, lines for the list already received must be drawn
    if (!c.coin || !c.ex || c.split) return;      // with an empty exchange the server returns alerts for all exchanges
    const k = key, n = ++alertReq.current;
    chartData.alerts(c.coin, c.ex).then(okOrThrow).then(d => {      // the server returns 200 {error} even on read errors — drawn as is it would show 'no alerts'
      if (k !== keyRef.current || !V.current || n < alertOk.current) return;
      alertOk.current = n;
      alertList.current = (d.alerts || []).filter((a: any) => !a.triggered);
      drawAlerts(); setAlerts(alertList.current);
      setReadErr('');      // a successful read clears only the read-failure message — reasons an add/delete failed stay (round 5 R-1)
    }).catch(e => { if (k === keyRef.current && n > alertOk.current) setReadErr(tr('Could not read price alerts — {why}', { why: e.message })); });      // a late failure is not shown if a newer read already succeeded
  };
  // after a successful add/delete, answers to reads sent earlier are an old list → raise the accepted number so they are dropped, and read again
  const reloadAlerts = (k: string) => { if (k !== keyRef.current) return; alertOk.current = ++alertReq.current; loadAlerts(); };
  // the 'current price' that sets a 🔔's direction (above/below) — if wrong, it is saved in the opposite direction and fires and disappears at the next check (batch 3 review A-5).
  // one 'last known price' and its time per symbol and exchange — written when live bars arrive (livePx) and on every ⚡fill. Bar data goes stale during tick, on backtest bars and on read failures, so this value comes first.
  // if the backtest's last bar opened after that time, its close is newer (batch 5 review L-1). Within the same bar it is unknowable which is newer, so the known value is used (D1 — not fixed)
  const known = useRef<Record<string, { c: number; at: number }>>({});
  const livePx = () => { const b = bars.current[bars.current.length - 1]; if (b) known.current[keyRef.current] = { c: b.c, at: Date.now() }; };
  const btItv = useRef('');      // interval used by the backtest bars on the chart (the answer's interval = the interval the strategy trades) — differs from c.interval on a screen where a live-bar read failed and other-interval bars remain (batch 5 review M-1). Used by the magnifier, legend and tick bar length
  const barItv = () => (c.barsKey.current.endsWith('|bt') && btItv.current) || c.interval;
  const addAlert = (price: number) => {
    // if the price scale and close belong to the previous symbol, an alert with the wrong direction (above/below) is saved and fires at once (round 5 P-1)
    // the message states 'what was true then' — like other failure messages it stays in the side panel after bars arrive, so 'not received yet' would become false
    if (!barsMine()) { setAlertErr(bars.current.length ? tr('Could not save the price alert — clicked before the selected bars arrived (the bars drawn then were from the previous selection)') : tr('Could not save the price alert — clicked before the selected bars arrived')); return; }
    const lb = bars.current[bars.current.length - 1], px = known.current[key];
    const last = px && !(c.barsKey.current.endsWith('|bt') && lb && px.at < utcSec(lb.t) * 1000) ? px.c : lb?.c ?? null;
    const k = key, who = c.coin;
    setAlertErr('');
    chartData.addAlert(c.coin, c.ex, roundAlert(price), alertDir(price, last)).then(okOrThrow)      // rejection = 200 {ok:false, error: reason}
      .then(() => reloadAlerts(k)).catch(e => setAlertErr((k === keyRef.current ? '' : who + ' ') + tr('Could not save the price alert — {why}', { why: e.message })));      // said even if the symbol changed meanwhile — otherwise one believes it was saved (R-04)
  };
  const delAlert = (id: string) => {
    const k = key, who = c.coin;
    setAlertErr('');
    // only {ok:false} means the alert is already gone on the server (deleted on another device) — not an error; re-read the list to remove it (12-25 review round 4 C-04). Not deleted = error present or ok missing
    chartData.delAlert(id).then(d => { if (d?.error || d?.ok == null) throw new Error(d?.error || tr('The server answer has no result')); })
      .then(() => reloadAlerts(k)).catch(e => setAlertErr((k === keyRef.current ? '' : who + ' ') + tr('Could not delete the price alert — {why}', { why: e.message })));
  };
  const keyRef = useRef(key); keyRef.current = key;

  // ── Compare line ──
  const [cmp, setCmp] = useState(''), [cmpErr, setCmpErr] = useState('');
  const cmpSer = useRef<any>(null), cmpPts = useRef<{ time: number; value: number }[]>([]);
  const dropCmp = () => { if (cmpSer.current && V.current) V.current.removeSeries(cmpSer.current); cmpSer.current = null; cmpPts.current = []; };
  // if the compare symbol's bar times are not among the chart's bars (grouped-bar backtest · other-interval answer), it would add time-axis slots just like the balance line → snap to the chart's bars. Again whenever the chart's bars are replaced wholesale (backtest bars · new selection's bars)
  const drawCmp = () => { if (cmpSer.current) cmpSer.current.setData(onBars(cmpPts.current, bars.current.map(b => utcSec(b.t)), true).pts); };
  useEffect(() => {
    dropCmp(); setCmpErr('');
    if (!cmp || !V.current || c.mode !== 'strategy') return;
    const k = key; let dead = false;
    chartData.stratCandles(c.strat, cmp, c.ex).then(okOrThrow).then(d => {
      if (dead || k !== keyRef.current) return;
      if (!d.ohlcv?.length) throw new Error(tr('No bars'));
      dropCmp();
      cmpSer.current = V.current.addLine({ color: '#ff7043', lineWidth: 2, priceScaleId: 'cmp', priceLineVisible: false, lastValueVisible: true, title: cmp + ' %' });
      V.current.priceScale('cmp').applyOptions({ scaleMargins: { top: 0.06, bottom: 0.22 }, visible: false });
      cmpPts.current = cmpSeries(d.ohlcv); drawCmp();
    }).catch(e => { if (!dead && k === keyRef.current) setCmpErr(tr('Could not draw the compare line {sym} — {why}', { sym: cmp, why: e.message })); });
    return () => { dead = true; };
  }, [cmp, key]);   // eslint-disable-line react-hooks/exhaustive-deps

  // ── 📊 Strategy overlay ──
  const [sr, setSr] = useState<'off' | 'backtest' | 'live'>('off');
  const srData = useRef<{ mode: string; trades: SrTrade[]; equity: { ts: number; equity: number }[]; initial: number; seedCoins?: number; stats: any; bench?: Bench | null; source?: string; cstep?: number; ls?: any } | null>(null);
  const srReq = useRef(0);      // request number — after off/on, late answers and late failures of earlier requests are dropped (F8)
  const srBt = useRef(false), srPending = useRef(false);               // switched to full-range backtest bars — polling and past bars paused
  const srEq = useRef<any>(null);
  const [srBox, setSrBox] = useState<ReturnType<typeof srView> & { head: string; hidden: number; noBars: boolean } | null>(null);
  const [srErr, setSrErr] = useState('');      // read failure — the status text is overwritten by the next bar refresh, so it stays in the side panel (12-24)
  const srFail = (m: string) => { c.setStatus(m); setSrErr(m); };
  const srClear = () => {
    if (srEq.current && V.current) V.current.removeSeries(srEq.current); srEq.current = null;
    V.current?.setMarkers([]);      // arrows too — if a read after turning off or switching fails, the previous overlay's (backtest) arrows read as the bot's real trades (12-24 review round 3 P1)
    setSrBox(null); setSrErr('');
  };
  const srApply = () => {
    const d = srData.current; if (!d || !V.current) return;
    const own = barsMine() ? bars.current : [];      // if the previous symbol's bars remain, the new symbol's trades are not placed on them
    const n = own.length;
    // if replay does not pass a cursor, all trades received — cutting at the last bar's start drops trades that ended inside the current bar from count, P&L and marks (round 4 R-01)
    // the replay cursor is read here, not by the caller — polling's late answers and 📊 on called without a cursor and revealed trades past it (X-1·R5)
    const cut = c.rplCut(), cur = cut?.cur ?? Infinity;
    const w = { f: cut?.f ?? (n ? utcSec(own[Math.max(0, n - 3000)].t) : -Infinity), t: Infinity };
    const v = srView(d.trades, d.equity, cur, w);
    // snap marks and balance points to the bar containing their time — trades end mid-bar, and the backtest balance is one point a day, so times differ from grouped bars (see onBars)
    const bt = own.map(b => utcSec(b.t));
    const mk = onBars(v.markers, bt), eq = onBars(v.equity, bt, true);
    if (!srEq.current) {
      srEq.current = V.current.addLine({ color: '#5b9cff', lineWidth: 1, priceScaleId: 'sreq', lastValueVisible: true, priceLineVisible: false, crosshairMarkerVisible: false });
      V.current.priceScale('sreq').applyOptions({ scaleMargins: { top: 0.78, bottom: 0 }, visible: false });
    }
    srEq.current.setData(eq.pts);
    V.current.setMarkers(mk.pts);      // marks are placed after replacing the balance line — placing them first leaves marks in shifted slots when slots the old line (points of the previous bar group) added disappear (persists with refresh off, 12-25 batch 4 review RF-1)
    const head = d.mode === 'backtest'
      ? tr('Backtest overlay{src}{step} — trades from the same engine as ops, replaying the past', { src: d.source ? ' · ' + tr('{src} settlement', { src: d.source }) : '', step: (d.cstep || 1) > 1 ? ' · ' + tr('{n}-bar group view', { n: d.cstep! }) : '' })
      : tr('Live bot trades (paper) — balance = total realised P&L');
    setSrBox({ ...v, head, hidden: mk.dropped, noBars: !bt.length });
  };
  const srLoad = (m: 'backtest' | 'live') => {
    if (c.mode !== 'strategy' || !c.strat || !c.coin) return;
    const k = keyRef.current, s = c.sel.current, n = ++srReq.current;   // sel includes the TF too (review front #4: filters old-TF backtest answers)
    srData.current = null; srClear(); c.setStatus(tr('Loading strategy trades…'));
    if (m === 'backtest') {
      chartData.backtest(c.strat, c.coin).then(d => {
        if (n !== srReq.current || k !== keyRef.current || s !== c.sel.current || srRef.current !== 'backtest') return;
        if (d.error) { srFail(tr('Backtest failed: {why}', { why: d.error })); if (srBt.current) { srBt.current = false; c.reload(); } return; }
        if ((d.trades || []).some((t: any) => t.pnl_usd == null)) throw new Error(tr('Some trades are missing P&L'));
        srData.current = {
          mode: 'backtest', trades: (d.trades || []).map((t: any) => normTrade(t.entry_time, t.exit_time, t.direction, t.pnl_usd)),
          equity: (d.equity || []).filter((e: any) => e.equity != null).map((e: any) => ({ ts: utcSec(e.t), equity: e.equity })),
          initial: d.initial, seedCoins: d.seed_coins, stats: d.stats || {}, bench: d.bench, source: d.source, cstep: d.candles_step || 1,
        };
        if (d.candles?.length) {   // switch the chart to the very bars the backtest used (full range)
          btItv.current = d.interval; srBt.current = true; bars.current = d.candles.slice(); c.barsKey.current = c.sel.current + '|bt';      // these bars' owner — with '|bt', live bars after the backtest is turned off replace them wholesale instead of merging
          V.current.setData(bars.current, { isNew: false, symbol: c.symbol(), interval: btItv.current, dateOnly: dateOnlyBars(c.barsKey.current, btItv.current), skipIndicators: true });      // legend interval = the interval the backtest actually used
          V.current.chart().timeScale().fitContent(); drawAlerts(); drawCmp();
        }
        srApply(); c.setStatus(tr('Backtest {n} trades · {m} bars', { n: d.trades?.length || 0, m: bars.current.length }));
        const lost = [d.candles_error && tr('Could not read the backtest bars — drawn over the current bars — {why}', { why: d.candles_error }), d.trades_error && tr('Some trades unreadable — {why}', { why: d.trades_error })].filter(Boolean).join(' · ');
        if (lost) setSrErr(lost);
      }).catch(e => { if (n === srReq.current && k === keyRef.current && s === c.sel.current && srRef.current === 'backtest') srFail(tr('Backtest failed: {why}', { why: e.message })); });      // same checks as the success path — a late failure stayed in another symbol's side panel (12-24 review L1)
    } else {
      if (srBt.current) { srBt.current = false; c.reload(); }
      // the server returns 200 {error, trades: []} even on ledger errors — drawn as is it would show '0 live trades' (same shape as D-1)
      Promise.all([chartData.trades(c.strat, c.coin, 500).then(okOrThrow), chartData.liveState(c.strat, c.coin).then(okOrThrow)]).then(([td, ls]) => {
        if (n !== srReq.current || k !== keyRef.current || srRef.current !== 'live') return;
        const raw = (td.trades || []).filter((t: any) => t.closed_at).sort((a: any, b: any) => utcSec(a.closed_at) - utcSec(b.closed_at));
        const ord = (td.trades || []).filter(isBotOrder);      // stock rebalancing = orders only (no exit records, no per-trade P&L) — leaving them out shows '0 live trades' (12-24 review O2)
        if (raw.some((t: any) => t.pnl_usd == null)) throw new Error(tr('Some trades are missing P&L'));      // adding them as 0 makes the balance line wrong
        let cum = 0;
        srData.current = {
          mode: 'live', trades: [...raw.map((t: any) => normTrade(t.opened_at, t.closed_at, t.side || t.trade_type, t.pnl_usd)), ...ord.map((t: any) => normTrade(t.opened_at, null, t.side || t.trade_type, null, true))],
          equity: raw.map((t: any) => { cum += t.pnl_usd; return { ts: utcSec(t.closed_at), equity: cum }; }), initial: 0, stats: {}, ls,
        };
        srApply(); c.setStatus(ord.length && !raw.length ? tr('{n} orders (rebalancing — no per-trade P&L)', { n: ord.length }) : tr('{n} live trades', { n: raw.length }));
      }).catch(e => { if (n === srReq.current && k === keyRef.current && srRef.current === 'live') srFail(tr('Could not read live trades — {why}', { why: e.message })); });
    }
  };
  const srRef = useRef(sr); srRef.current = sr;
  const srToggle = (m: 'off' | 'backtest' | 'live') => {
    setSr(m); srRef.current = m;
    if (m === 'off') { srData.current = null; srClear(); if (srBt.current) srBt.current = false; c.reload(); return; }
    srLoad(m);
  };

  // ── ⚡Tick (browser → Binance public WebSocket, no server load) ──
  // fills are Binance USDT prices — a different scale from KRW (Upbit) and stock bars (dollar fill prices were drawn on KRW bars, the rest of batch 5 review K-1). Left on and moved to such a chart it pauses, and resumes on return
  const tickOk = c.ex === 'binance' || c.ex === 'okx';
  const [tickOn, setTick] = useState(false), tick = tickOn && tickOk;
  const [tape, setTape] = useState({ n: 0, buy: 0, sell: 0, px: 0, err: '' });
  useEffect(() => {
    if (!tick || !c.coin) return;
    const sym = c.coin.toUpperCase().replace(/USDT$/, '') + 'USDT';
    let ws: WebSocket | null = null, alive = true, retry: any;
    const acc = { n: 0, buy: 0, sell: 0, px: 0, err: '' };
    const paint = setInterval(() => setTape({ ...acc }), 500);   // redrawing on every fill is heavy
    const open = () => {
      try { ws = new WebSocket(`wss://stream.binance.com:9443/ws/${sym.toLowerCase()}@aggTrade`); } catch { acc.err = tr('Could not open the trade stream in this browser'); c.setStatus(tr('WebSocket unavailable')); return; }
      ws.onmessage = ev => {
        let d: any; try { d = JSON.parse(ev.data); } catch { acc.err = tr('Could not read a received trade'); return; }
        const p = +d.p, q = +d.q; if (!(p > 0 && q > 0)) { acc.err = tr('A received trade has odd values'); return; }
        acc.err = ''; acc.n++; if (d.m) acc.sell += q; else acc.buy += q; acc.px = p; known.current[key] = { c: p, at: Date.now() };
        if (!barsMine()) return;      // no bars for the new symbol yet — not drawn on the previous symbol's bars
        // each fill extends the last bar 'on the chart now' and goes into the bar data — keeping it separately went out of step on every bar read, backtest bars and symbol change (P-2·P-3·P-7), and avoiding that meant pausing bar reads during ⚡
        const bs = bars.current, lb = bs[bs.length - 1], t0 = lb ? utcSec(lb.t) : -Infinity;
        const b = tickBar(lb ? { t: t0, o: lb.o, h: lb.h, l: lb.l, c: lb.c, v: lb.v || 0 } : null, { p, q, T: +d.T }, tfMs(barItv()) || tfMs('1d'));      // bar length per fill — other-interval backtest bars can be loaded during tick (R-4)
        if (b.t < t0) return;      // late fill for an earlier bar
        const row = { t: b.t === t0 ? lb.t : new Date(b.t * 1000).toISOString().slice(0, 19), o: b.o, h: b.h, l: b.l, c: b.c, v: b.v };
        if (b.t === t0) bs[bs.length - 1] = row; else bs.push(row);
        V.current?.tick({ time: b.t, o: b.o, h: b.h, l: b.l, c: b.c, v: b.v });
      };
      ws.onclose = () => { if (alive) { acc.err = tr('Trade stream dropped, reconnecting every 3 seconds'); retry = setTimeout(open, 3000); } };
    };
    open();
    return () => { alive = false; clearTimeout(retry); clearInterval(paint); try { ws?.close(); } catch { /* closed */ } };
  }, [tick, key, c.interval]);   // eslint-disable-line react-hooks/exhaustive-deps
  const tickToggle = () => { if (tick) { setTick(false); if (!srBt.current) c.reload(); } else { setTick(true); setTape({ n: 0, buy: 0, sell: 0, px: 0, err: '' }); } };      // with backtest bars loaded, live bars do not overwrite them, so nothing is re-read either — the status got stuck at 'Loading…' (F10)

  // ── 🔍 Magnifier: the path inside one bar ──
  const [mag, setMag] = useState(false);
  const magRef = useRef(mag); magRef.current = mag;
  const [magBox, setMagBox] = useState<MagBox | null>(null);
  const magReq = useRef(0);
  const openMag = (barTime: number) => {
    const b = bars.current.find(x => utcSec(x.t) === barTime); if (!b) return;
    const no = ++magReq.current;      // late answers for a bar clicked earlier are dropped
    // not opened if the remaining bars are from the previous selection — it put the new symbol's name on the old symbol's bars and asked for the new symbol's in-bar data (batch 7 review F-5)
    if (!barsMine()) { setMagBox({ title: tr('🔍 Magnifier'), badge: tr('Not opened — the bars drawn when clicked were from the previous selection'), real: false, kind: 'line', path: [], dateOnly: false }); return; }
    const t = b.t;
    const dayBar = dateOnlyBars(c.barsKey.current, barItv());      // stock daily·weekly·monthly bars have no time (date only) — converting to a time adds a '09:00 KST' that was not there (N-3). The interval is that of the bars on the chart (the backtest bars' interval if loaded — batch 5 M-1)
    setMagBox({ title: `🔍 ${c.coin} ${barItv()} · ${dayBar ? dayOnly(t) : kstShort(t) + ' KST'}`, badge: '…', real: false, kind: 'line', path: [], dateOnly: dayBar });
    chartData.magnify(c.coin, t, b, barItv() || '2h').then(d => {
      if (no !== magReq.current) return;
      if (d.error) { setMagBox(m => m && { ...m, badge: tr('Error: {why}', { why: d.error }) }); return; }
      const real = d.fill_resolution === 'real_subbar';
      setMagBox(m => m && { ...m, real, kind: d.kind, path: d.path || [],
        badge: real ? tr('Measured {src} · {n} (real data inside the bar)', { src: (d.source || '').replace('real_subbar:', ''), n: d.n_subbars }) : tr('Synthetic O→H→L→C · no data inside the bar (assumed path)') });
    }).catch(e => { if (no === magReq.current) setMagBox(m => m && { ...m, badge: tr('Error: {why}', { why: e.message }) }); });
  };
  const onChartClick = (p: any) => { if (magRef.current && !p.paneIndex && p.time !== undefined) openMag(p.time); };

  // selection changed: compare and alerts afresh, strategy overlay again for the new selection
  const onSelection = () => {
    // raise the accepted number too — answers to reads sent before returning to this selection are an old list (if all later reads failed, that answer was accepted and 'Could not read' was cleared too, batch 3 review round 1 A-3)
    clearAlerts(); alertOk.current = ++alertReq.current; loadAlerts();      // clear the previous symbol's alert prices and lines (12-24 review round 3 P4) and re-read at once — reading only after bars arrive made active alerts silently vanish while bar reads failed (12-25 review round 4 C-01)
    setCmp(''); srBt.current = false; srData.current = null; srClear();      // drop the previous selection's overlay data too — kept, it redraws the previous symbol's trade marks and balance line as soon as new bars arrive (12-24 review O8)
    ++srReq.current;      // drop late answers to requests from the previous selection — returning A→B→A, the symbol matches so every other check passes (12-26 review round 3)
    srPending.current = srRef.current === 'live';   // live-trade marks after new bars arrive
    if (srRef.current === 'backtest' && !c.split) srLoad('backtest');      // the backtest is drawn on the settlement's bars — waiting for live bars leaves the previous symbol's backtest when those bars fail
  };
  const afterFresh = () => { if (srPending.current && srRef.current !== 'off') { srPending.current = false; srLoad(srRef.current as 'backtest' | 'live'); } };

  return {
    // ChartPage hook points
    bt: () => srBt.current,                   // backtest bars are on the chart — polling and past bars pause, live answers do not overwrite. ⚡Tick does not pause (bars and holdings keep updating even if fills stop, P-2·P-5)
    onAlert: addAlert, onChartClick, onSelection, loadAlerts, drawAlerts, closeMag: () => setMagBox(null),
    overlayOff: () => srRef.current !== 'off', // during the overlay, strategy markers instead of bot position markers
    srApply, afterFresh, drawCmp, livePx, srOn: () => srRef.current !== 'off',
    // screen
    toolbar: (
      <span className="seg" aria-label={tr('Extras')} style={c.split ? { display: 'none' } : undefined}>
        <button id="srBtn" disabled={c.mode !== 'strategy'} className={sr !== 'off' ? 'on' : ''} title={tr('Overlay strategy trades')}
          onClick={() => srToggle(sr === 'off' ? 'backtest' : 'off')}>📊</button>
        {sr !== 'off' ? (
          <select value={sr} aria-label={tr('Overlay')} onChange={e => srToggle(e.target.value as 'backtest' | 'live')}>
            <option value="backtest">{tr('Backtest')}</option><option value="live">{tr('Live trades')}</option>
          </select>) : null}
        <button id="tickBtn" disabled={!tickOk} className={tick ? 'on' : ''} title={tickOk ? tr('⚡Tick — update the current bar from Binance live trades') : tr('⚡Tick uses Binance dollar trade prices, so it is not used on KRW or stock charts')} onClick={tickToggle}>⚡</button>
        <button id="magBtn" className={mag ? 'on' : ''} title={tr('Magnifier — click a bar to see its path inside the bar')} onClick={() => { setMag(m => !m); setMagBox(null); }}>🔍</button>
        {c.mode === 'strategy' ? (
          <select value={cmp} aria-label={tr('Compare')} onChange={e => setCmp(e.target.value)}>
            <option value="">{tr('+Compare')}</option>{c.coins.filter(x => x !== c.coin).map(x => <option key={x}>{x}</option>)}
          </select>) : null}
      </span>
    ),
    side: (
      <>
        {srErr ? <div className="srbox down">{srErr}</div> : null}
        {cmpErr ? <div className="srbox down">{cmpErr}</div> : null}
        {srBox ? (
          <div className="srbox">
            <div className="muted">{srBox.head}</div>
            {srData.current?.mode === 'live' ? <div className="muted">{tr('Last read — new trades and orders are not re-read while it is on (turn it on again to re-read)')}</div> : null}
            {srData.current?.mode === 'backtest' ? (
              <div>{tr('Balance')} <b>{srBox.bal != null ? '$' + Math.round(srBox.bal).toLocaleString() : '—'}</b>
                {srBox.bal != null && srData.current.initial ? <span className={pnlClass((srBox.bal / srData.current.initial - 1) * 100)}> {signed((srBox.bal / srData.current.initial - 1) * 100, 2)}%</span> : null}</div>) : null}
            {srData.current?.trades.length && srData.current.trades.every(t => t.order) ? <div>{tr('{n} orders · rebalancing, so there is no per-trade P&L', { n: srBox.orders })}</div>
              : <div>{tr('P&L')} <b className={pnlClass(srBox.cum, 0)}>{signed(srBox.cum, 0, '$')}</b> · {tr('Trades')} {srBox.n} · {tr('Win rate')} {srBox.n ? `${Math.round(srBox.wins / srBox.n * 100)}%` : '—'}</div>}
            {srData.current?.mode === 'backtest' ? (
              <div className="muted">{tr('All:')} MDD {srData.current.stats.mdd ?? '—'}% · Calmar {srData.current.stats.calmar ?? '—'} · Sharpe {srData.current.stats.sharpe ?? '—'} · n={srData.current.stats.n ?? '—'}</div>) : null}
            {srData.current?.mode === 'backtest' && (srData.current.seedCoins ?? 1) > 1 ? <div className="muted">{tr('Return and MDD are this symbol\'s share of the seed shared by {n} symbols', { n: srData.current.seedCoins! })}</div> : null}
            {srData.current?.mode === 'backtest' ? <BenchLine cagr={srData.current.stats.cagr} bench={srData.current.bench} name={c.coin} /> : null}
            {srBox.hidden ? <div className="muted">{srBox.noBars ? tr('Not drawing {n} marks — the selected bars are not on the chart', { n: srBox.hidden }) : tr('Not drawing {n} marks after the last bar received ended', { n: srBox.hidden })}</div> : null}
            {srBox.rows.length ? (
              <table><thead><tr><th>{tr('Entry')}</th><th>{tr('Exit')}</th><th>{tr('Side')}</th><th>{tr('P&L $')}</th></tr></thead><tbody>
                {srBox.rows.map((t, i) => (
                  <tr key={i}><td>{t.entry ? kstShort(t.entry) : '—'}</td><td>{t.exit ? kstShort(t.exit) : '—'}</td>
                    <td className={t.long === null ? 'muted' : t.long ? 'up' : 'down'}>{t.long === null ? '—' : t.long ? tr('long') : tr('short')}</td>
                    <td className={pnlClass(t.pnl, 0)}>{signed(t.pnl, 0)}</td></tr>))}
              </tbody></table>) : null}
          </div>) : null}
        {readErr ? <div className="alerts down">{readErr}</div> : null}
        {alertErr ? <div className="alerts down">{alertErr}</div> : null}
        {alerts.length ? (
          <div className="alerts"><b>🔔 {tr('Price alerts')}</b>
            {alerts.map(a => <div key={a.id}>{a.dir === 'above' ? '▲' : '▼'} {a.price} <button className="adel" title={tr('Delete')} onClick={() => delAlert(a.id)}>✕</button></div>)}
          </div>) : null}
        {tick ? (
          <div className="tape"><b>⚡ {c.coin}USDT</b> <span className="muted">{tr('{n} trades', { n: tape.n })}</span>
            <div className="tapebar"><div style={{ width: `${(tape.buy / ((tape.buy + tape.sell) || 1) * 100).toFixed(1)}%` }} /></div>
            <div>{tr('Buy')} <b className="up">{tape.n ? `${(tape.buy / (tape.buy + tape.sell) * 100).toFixed(1)}%` : '—'}</b> · {tr('Sell')} <b className="down">{tape.n ? `${(tape.sell / (tape.buy + tape.sell) * 100).toFixed(1)}%` : '—'}</b></div>
            {tape.err ? <div className="down">{tr('{err} — below are the last values received', { err: tape.err })}</div> : null}
            <div className="muted">{tr('Price {px} · from Binance trades', { px: tape.px || '—' })}</div>
          </div>) : null}
      </>
    ),
    modal: magBox ? <MagModal key={String(magBox.dateOnly)} box={magBox} onClose={() => setMagBox(null)} /> : null,
  };
}

interface MagBox { title: string; badge: string; real: boolean; kind: string; path: any[]; dateOnly: boolean }
function MagModal({ box, onClose }: { box: MagBox; onClose: () => void }) {
  const el = useRef<HTMLDivElement>(null), ch = useRef<any>(null);
  useEffect(() => {
    const CV = (window as any).ChartView;
    ch.current = CV.mkChart(el.current, { dateOnly: box.dateOnly, timeScale: { secondsVisible: true } });
    return () => { ch.current.remove(); ch.current = null; };
  }, []);
  useEffect(() => {
    const CV = (window as any).ChartView, c = ch.current; if (!c || !box.path.length) return;
    const s = box.kind === 'candles'
      ? CV.addCandle(c, { upColor: '#26a69a', downColor: '#ef5350', borderVisible: false, wickUpColor: '#26a69a', wickDownColor: '#ef5350' })
      : CV.addLine(c, { color: '#ffa726', lineWidth: 2, pointMarkersVisible: true, lastValueVisible: false });
    s.setData(box.kind === 'candles' ? box.path.map(p => ({ time: utcSec(p.t), open: p.o, high: p.h, low: p.l, close: p.c }))
      : box.path.map(p => ({ time: utcSec(p.t), value: p.value })));
    const z = box.path[box.path.length - 1]; CV.fitPrice(s, box.kind === 'candles' ? z.c : z.value);
    c.timeScale().fitContent();
    return () => { try { c.removeSeries(s); } catch { /* already gone */ } };
  }, [box.path, box.kind]);
  return (
    <div className="magbox panel" id="magbox">
      <div className="head"><b>{box.title}</b><button title={tr('Close')} onClick={onClose}>✕</button></div>
      <div className={box.real ? 'up' : 'muted'}>{box.badge}</div>
      <div ref={el} className="magchart" />
    </div>
  );
}
