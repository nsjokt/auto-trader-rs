// /app/chart — port of the /tv chart tool, 3a (selection · bars · loading past bars · indicators · position/trade marks · bottom panel).
// Drawing · indicator computation · legend = the same dashboard/chart_view.js (window.ChartView) as /tv — one source.
import { useCallback, useEffect, useRef, useState } from 'react';
import { store } from '../lib/storage';
import { useQuery } from '@tanstack/react-query';
import { Link } from 'react-router-dom';
import SplitView from '../components/SplitView';
import { useExtras } from '../chart/useExtras';
import { dropLines, moveLines, PLine } from '../chart/extras';
import { chartData } from '../chart/data';
import { tradeKey } from '../lib/selection';
import { pnlClass, pnlText, signed, usd } from '../lib/format';
import { dayOnly } from '../lib/time';
import { keys, ko, press, reasonKo } from '../board/lib';
import { msg, srv, t as tr, getLang } from '../i18n';
import {
  Bar, IND_DEFS, PRESETS, applyPreset, presetFor, coinOf, fmtPx, holdTxt, stopText, indFromCfg, kstShort, lazyDecision,
  isBotOrder, loadInd, mergeByTime, okOrThrow, orderWord, overlayFor, parseDeepLink, posPnlPct, saveInd, stratForEngine, utcSec, IndState, LivePos,
  DRAW_TOOLS, RPL_MS, dateOnlyBars, replayRange, replayStart,
} from '../chart/model';
// Chart library = the standalone file from the same package as the screen bundle, served by our server. It used to load 5.2.0 from outside (unpkg), a different version from the engine-screen chart and screen tests on 5.3.0 (12-25 batch 2 review)
import LWC_URL from '../../node_modules/lightweight-charts/dist/lightweight-charts.standalone.production.js?url';

/* eslint-disable @typescript-eslint/no-explicit-any */
declare global { interface Window { ChartView?: any; LightweightCharts?: any } }
function script(src: string) {
  return new Promise<void>((ok, bad) => {
    const s = document.createElement('script'); s.src = src; s.onload = () => ok(); s.onerror = () => bad(new Error(src));
    document.head.appendChild(s);
  });
}
let cvReady: Promise<void> | null = null;
const ensureChartView = () => (cvReady ??= (async () => {
  if (!window.LightweightCharts) await script(LWC_URL);
  if (!window.ChartView) await script(chartData.chartViewUrl);
})());

interface Meta { interval?: string; view?: string; exchange?: string; exchange_locked?: boolean; watchlist?: string[]; operating?: boolean; preset?: string; error?: string }
const TFS: [string, string][] = [['', msg('Auto')], ['15m', '15m'], ['1h', '1h'], ['2h', '2h'], ['4h', '4h'], ['1d', '1D'], ['1w', '1W']];

const sizeText = (v: number | null | undefined) => (v == null ? tr('size unknown') : `$${Math.round(v)}`);

export default function ChartPage() {
  const dl = useRef(parseDeepLink(location.search)).current;
  const [strats, setStrats] = useState<Record<string, Meta>>({});
  const [mode, setMode] = useState<'strategy' | 'free'>('strategy');
  const [strat, setStrat] = useState(dl.strat || '');
  const [coin, setCoin] = useState(dl.coin || '');
  const [ex, setEx] = useState(dl.ex || '');
  const [tf, setTf] = useState(dl.tf || '');
  const [iv, setIv] = useState(10);
  const [ind, setInd] = useState<IndState>(() => loadInd(store));
  const [status, setStatus] = useState('');
  const [stratErr, setStratErr] = useState('');      // strategy list failure — kept in the status text it was soon overwritten by 'Chart ready', leaving a blank screen with no reason (12-24 review round 3 P10)
  const [pos, setPos] = useState<{ ps: LivePos[]; last: number | null; realized: number | null; err?: string } | null>(null);
  const [menu, setMenu] = useState(false);
  const [edit, setEdit] = useState<string | null>(null);
  const [tab, setTab] = useState<'pos' | 'watch' | 'trades'>('pos');
  const [selTrade, setSelTrade] = useState<string | null>(null);      // tradeKey: a new trade in front would move a row number to another trade
  const [ready, setReady] = useState(false);
  const [indErr, setIndErr] = useState('');
  const [drawErr, setDrawErr] = useState('');      // could not save drawings · could not read saved drawings
  const [drawMode, setDrawMode] = useState<string | null>(null);
  const [moreTools, setMoreTools] = useState(false);
  const drawModeRef = useRef<string | null>(null);
  const [rpl, setRpl] = useState<{ on: boolean; idx: number; playing: boolean }>({ on: false, idx: 0, playing: false });
  const rplRef = useRef(rpl); rplRef.current = rpl;
  const drawEdit = useRef<HTMLDivElement>(null), measure = useRef<HTMLSpanElement>(null);
  const [extra, setExtra] = useState('');   // coin picked from the position list, outside the watchlist

  const box = useRef<HTMLDivElement>(null), legend = useRef<HTMLDivElement>(null), objtree = useRef<HTMLDivElement>(null);
  const V = useRef<any>(null);
  const bars = useRef<Bar[]>([]);
  const sel = useRef('');                     // current selection — late answers are dropped
  const lazy = useRef({ loading: false, noMore: false, emptyUntil: 0, restoring: false });
  const lines = useRef<PLine[]>([]), selLines = useRef<PLine[]>([]);
  const pendingJump = useRef<{ of: string; at: number | null } | null>(null);      // of = the selection it was meant for: when its bars fail, the next symbol must not jump there
  const indRef = useRef(ind); indRef.current = ind;
  const whole = useRef(false);        // this change = the user picked a preset (every indicator field was chosen)
  const notUser = useRef(false);      // this settings change = not a field the user chose (came from the saved copy · strategy's default indicators) → not saved
  // 'strategy|symbol' while showing the strategy's default indicators. Defaults are only shown, never saved — when they were saved, "which symbol is this for now" went wrong four times and overwrote other symbols' or earlier settings (S19-1·Neon round 1 #1·#2·round 2 #1·#2)
  const preset = useRef<string | null>(null);
  const meta = strats[strat] || {};
  const wl = meta.watchlist || [];
  const coins = mode === 'free' ? [] : extra && !wl.includes(extra) ? [...wl, extra] : wl;
  const exOpts = mode === 'free' ? ['binance', 'okx'] : [meta.exchange || (meta.view === 'split' ? 'binance' : 'okx'), ...(meta.exchange_locked ? [] : ['binance', 'okx'])]
    .filter((x, i, a) => a.indexOf(x) === i);
  const symOf = `${mode}|${strat}|${coin}|${ex}`, selKey = `${symOf}|${tf}`;
  sel.current = selKey;
  const split = mode === 'strategy' && meta.view === 'split';   // two-market strategy: three charts — Upbit · Binance · premium (fixed to daily bars)

  // strategy list · free symbols
  useEffect(() => { chartData.strategies().then(okOrThrow).then(setStrats).catch(e => setStratErr(tr('Could not read the strategy list — {why} · refresh to read it again', { why: e.message }))); }, []);
  const { data: freeSyms, error: symErr } = useQuery({ queryKey: ['tvsyms'], queryFn: () => chartData.symbols().then(okOrThrow), enabled: mode === 'free', refetchInterval: false });
  useEffect(() => {   // selection fix-up: no strategy → first running strategy; coin and exchange pulled into the list
    if (mode !== 'strategy' || !Object.keys(strats).length) return;
    if (!strats[strat]) { setStrat(Object.keys(strats).find(k => strats[k].operating !== false) || Object.keys(strats)[0]); return; }
    if (!coins.includes(coin)) setCoin(coins[0] || '');
    if (!exOpts.includes(ex)) setEx(exOpts[0]);
  }, [mode, strats, strat, coin, ex]);   // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => { if (mode === 'free') { if (!coin) setCoin('BTC'); if (!['binance', 'okx'].includes(ex)) setEx('binance'); } }, [mode]);   // eslint-disable-line react-hooks/exhaustive-deps

  // create the chart (once)
  useEffect(() => {
    let dead = false;
    ensureChartView().then(() => {
      if (dead || !box.current) return;
      V.current = window.ChartView.create({
        priceEl: box.current, legendEl: legend.current, objtreeEl: objtree.current, computeUrl: chartData.computeUrl, drawUrl: chartData.drawUrl,
        indEditEl: drawEdit.current, measureEl: measure.current, onDrawMode: (m: string | null) => { drawModeRef.current = m; setDrawMode(m); },
        onAlert: (price: number) => xRef.current.onAlert(price),
        persistNs: 'tvchart', timeMode: 'unix', drawSync: true,
        ind: { ma1: { color: '#f0b90b' }, ma2: { color: '#2962ff' } },
        layerProvider: () => ({ ui: { show: indRef.current.show, CFG: indRef.current.cfg, chartType: indRef.current.chartType, logScale: indRef.current.logScale } }),
        onDrawErr: setDrawErr, tr,
        onIndErr: (l: [string, string][]) => setIndErr(l.map(([k, m]) => `${tr(IND_DEFS.find(d => d.k === (/^(ma\d|ema)$/.test(k) ? 'ma' : k))?.name ?? msg('Indicator'))}: ${srv(m)}`).join(' · ')),
        onLayers: (l: any) => {
          if (preset.current) return;      // showing the strategy's default indicators — so the saved settings do not revert them
          const ui = l.ui || {};
          notUser.current = true;
          setInd(s => ({ cfg: { ...s.cfg, ...(ui.CFG || {}) }, show: { ...s.show, ...(ui.show || {}) },
            chartType: typeof ui.chartType === 'string' ? ui.chartType : s.chartType, logScale: typeof ui.logScale === 'boolean' ? ui.logScale : s.logScale }));
        },
      });
      const s = indRef.current;
      V.current.setIndConfig(indFromCfg(s.cfg, s.show), s.show.vol); V.current.setChartType(s.chartType); V.current.setLog(s.logScale);
      V.current.chart().timeScale().subscribeVisibleLogicalRangeChange((r: any) => { if (r && !lazy.current.restoring) lazyRef.current(r.from); });
      V.current.chart().subscribeClick((p: any) => { if (!drawModeRef.current) xRef.current.onChartClick(p); });
      setStatus(tr('Chart ready'));
      setReady(true);
    }).catch(e => setStatus(tr('Chart module failed: {why}', { why: e.message })));
    return () => { dead = true; };
  }, []);   // eslint-disable-line react-hooks/exhaustive-deps

  // indicator settings → chart · save (same key as /tv)
  useEffect(() => {
    saveInd(store, ind);
    const seen = notUser.current, all = whole.current; notUser.current = whole.current = false;
    if (!V.current) return;
    V.current.setIndConfig(indFromCfg(ind.cfg, ind.show), ind.show.vol); V.current.setChartType(ind.chartType); V.current.setLog(ind.logScale);
    // what is saved = fields the user changed while the selected symbol's bars are drawn. Settings from the saved copy, the strategy's defaults and changes while waiting for new bars count only as 'seen' — without moving the baseline, returning to the previous symbol and changing another field saves them to it too (Neon 12-25 #2)
    V.current.saveLayers(seen, all, !barsKey.current.startsWith(symOf + '|'));
  }, [ind]);   // eslint-disable-line react-hooks/exhaustive-deps
  // changing the bar type changes the price series (candle ↔ line) — lines drawn on the old series (alerts · positions · selected trade) are no longer visible, so they move to the current series (batch 3 review round 1 A-6 · batch 5 review C-1)
  useEffect(() => {
    if (!V.current) return;
    xRef.current.drawAlerts();
    for (const r of [lines, selLines]) r.current = moveLines(r.current, V.current.priceSeries());
  }, [ind.chartType]);

  // drawing save key = the symbol's ticker (in the live bars answer). Noted per selection — holding only the last one lost the name when a read failed after A→B→A, so drawings were not saved (batch 12 review D6)
  const names = useRef<Record<string, string>>({}), symRef = useRef(''); symRef.current = symOf;
  const barItv = useRef(''), barsKey = useRef('');
  // bot trade and holding overlay: draws the last read (ovl) against the current bars — again after past bars are prepended (marks for trades before the first bar stayed on a later bar, R-5)
  const ovl = useRef<{ key: string; td: any; ls: any } | null>(null);
  const paintOvl = useCallback(() => {
    const d = ovl.current; if (!d || d.key !== sel.current || !V.current) return;
    const ser = V.current.priceSeries(), last = bars.current[bars.current.length - 1]?.c ?? null;
    const o = overlayFor(d.ls.positions || [], d.td.trades || [], last, bars.current.map(b => utcSec(b.t)), indRef.current.show.tr, d.key.split('|')[3] === 'equity');      // selection key = mode|strategy|symbol|exchange|interval
    dropLines(lines.current);
    lines.current = o.lines.map(l => [ser, ser.createPriceLine({ ...l, axisLabelVisible: true })] as PLine);
    if (!xRef.current.srOn()) V.current.setMarkers(o.markers);      // during the overlay its arrows are not overwritten (12-24 review round 3 P2) — only lines are refreshed
  }, []);
  const render = useCallback((isNew: boolean, shift = 0) => {
    V.current.setData(bars.current, { isNew, symbol: names.current[symRef.current] || '', interval: barItv.current, dateOnly: dateOnlyBars(barsKey.current, barItv.current), preserveZoom: !isNew, zoomShift: shift });
    if (shift && rplSaved.current) rplSaved.current = { from: rplSaved.current.from + shift, to: rplSaved.current.to + shift };
    if (shift) setRpl(r => (r.on ? { ...r, idx: r.idx + shift } : r));      // the replay cursor shifts by the bars added too — without it the paused bar moved into the past and fewer trades showed (P-6)
    if (shift) { if (xRef.current.srOn()) xRef.current.srApply(); else paintOvl(); }      // past bars prepended — marks for trades in that span too (X-2·R-5)
    xRef.current.drawCmp();      // re-fit the compare line to the bars on every draw — not only for new bars but when past bars are prepended (it used to stay cut to the first range, 12-25 batch 4 review W4-4·RF-1)
  }, []);

  const drawFail = (e: Error) => setStatus(tr('Could not draw trades and holdings: {why}', { why: e.message }));      // read failures are written in the side panel inside overlay
  // position and trade overlay — position lines always (12-09)
  const overlay = useCallback(async (key: string) => {
    if (mode !== 'strategy' || !V.current) return;
    let td, ls;
    try { [td, ls] = await Promise.all([chartData.trades(strat, coin, 100).then(okOrThrow), chartData.liveState(strat, coin).then(okOrThrow)]); }
    catch (e: any) {   // something unreadable is not drawn as 'no positions'·'+$0' (12-24 D-1) — for the same selection the chart's lines and marks stay as last read (empty right after the selection changes)
      if (sel.current === key) setPos({ ps: [], last: null, realized: null, err: String(e?.message || e) });
      return;
    }
    if (sel.current !== key) return;
    ovl.current = { key, td, ls }; paintOvl();
    setPos({ ps: ls.positions || [], last: bars.current[bars.current.length - 1]?.c ?? null, realized: ls.realized_pnl_usd ?? null });      // the holdings panel is set only here where the ledger was read — if paintOvl set it, 'Could not read' would be overwritten by old holdings when past bars are prepended (batch 12 review P-1)
  }, [mode, strat, coin]);

  // load bars: fresh when the selection changes, merged when polling (zoom kept)
  const load = useCallback(async (isNew: boolean) => {
    if (!V.current || !coin || (mode === 'strategy' && !strat) || !ex || split) return;
    const key = selKey;
    // if the new selection's bars fail, the chart keeps the previous selection's bars — the name is the new symbol but the bars are the old one (12-24 review round 3 P5)
    const fail = (m: string) => setStatus(barsKey.current && barsKey.current !== key && barsKey.current !== key + '|bt' && bars.current.length ? tr('Failed: {why} — the bars drawn now are from the previous selection', { why: m }) : barsKey.current === key + '|bt' ? tr('Failed: {why} — the bars drawn now are backtest bars', { why: m }) : tr('Failed: {why}', { why: m }));
    setStatus(tr('Loading…'));
    try {
      const d = mode === 'free'
        ? await chartData.candles(coin, tf || '1d', ex)
        : await chartData.stratCandles(strat, coin, ex, tf);
      if (sel.current !== key || xRef.current.bt()) return;   // backtest bars are not overwritten by a live answer
      if (d.error || !d.ohlcv) { fail(d.error || tr('no data')); return; }
      // review front #6: even if the new selection's first load is late or fails, polling must not merge new-coin bars into old-coin bars
      const fresh = isNew || barsKey.current !== key;
      if (fresh) { bars.current = d.ohlcv.slice(); barsKey.current = key; lazy.current = { loading: false, noMore: false, emptyUntil: 0, restoring: false }; }
      else bars.current = mergeByTime(bars.current, d.ohlcv);
      const symbol = mode === 'free' ? coin + 'USDT' : d.symbol || coin;
      names.current[symOf] = symbol; barItv.current = d.interval || tf || '1d';
      if (preset.current !== `${mode === 'free' ? '' : strat}|${symbol}`) preset.current = null;      // a different symbol (different strategy) arrived — its saved copy wins. Compared by the symbol of the bars that actually came, not guessed from the list or exchange (Neon 12-25 #1)
      xRef.current.livePx(); render(fresh);
      setStatus(tr('{n} bars · {ex} · {time}', { n: bars.current.length, ex: ko(ex), time: new Date().toLocaleTimeString(getLang()) }));
      if (xRef.current.srOn()) xRef.current.srApply();
      else if (mode === 'strategy') { overlay(key).catch(drawFail); } else { V.current.setMarkers([]); setPos(null); }
      if (fresh) { xRef.current.loadAlerts(); xRef.current.afterFresh(); }
      if (isNew && pendingJump.current) { const j = pendingJump.current; pendingJump.current = null; if (j.at != null && j.of === `${strat}|${coin}`) jumpTo(j.at); }
    } catch (e: any) { if (sel.current === key) fail(e.message); }
  }, [selKey, overlay, render]);   // eslint-disable-line react-hooks/exhaustive-deps
  const loadRef = useRef(load); loadRef.current = load;
  // 12-21: apply turning past-trade marks on or off (including when the server-saved setting arrives) at once — without it, marks drawn with the default (on) stayed until the next refresh
  useEffect(() => {
    if (ready && mode === 'strategy' && barsKey.current === sel.current) overlay(sel.current).catch(drawFail);
  }, [ind.show.tr]);   // eslint-disable-line react-hooks/exhaustive-deps

  useEffect(() => {
    if (!ready) return;
    ovl.current = null; dropLines(lines.current); dropLines(selLines.current); setSelTrade(null);   // the ledger read for the previous selection too — returning A→B→A redrew positions closed in between (P-1) · review front #3: also clear the clicked trade's lines
    V.current?.setMarkers([]); setPos(null);   // clear the previous selection's marks and holdings here too — if the new selection's ledger read fails or the overlay is on, there is no chance to redraw and the old symbol's marks stay on the new bars (12-24 review A1·O7)
    setRpl(r => (r.on ? { on: false, idx: 0, playing: false } : r));   // selection changed → replay ends
    if (split) V.current?.setDrawMode(null);
    xRef.current.onSelection();
    load(true);
  }, [ready, selKey]);   // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => {   // polling — paused during replay (it conflicts with scrubbing the visible range)
    if (!ready || iv <= 0 || rpl.on) return;
    const h = setInterval(() => { if (!xRef.current.bt()) loadRef.current(false); }, iv * 1000);   // paused while backtest bars are shown
    return () => clearInterval(h);
  }, [ready, selKey, iv, rpl.on]);   // eslint-disable-line react-hooks/exhaustive-deps

  // past bars — when within 8 bars of the left edge (off in free mode: no strategy history)
  const historyOnce = async (key: string): Promise<number> => {
    const oldest = bars.current[0], own = barsKey.current;
    const d = await chartData.history(strat, coin, ex, utcSec(oldest.t) * 1000, tf);
    // dropped if the chart's bars changed while waiting (📊 backtest bars loaded or turned off) — live past bars were mixed into backtest bars. Opening the screen fits everything, so a past-bars request goes out at once (12-25 batch 4 · batch 3 review round 2 B-3)
    if (sel.current !== key || barsKey.current !== own) return -1;
    if (d.error) throw new Error(d.error);
    const older = (d.ohlcv || []).filter((c: Bar) => utcSec(c.t) < utcSec(oldest.t));
    if (!older.length) { if (d.history_supported === false) lazy.current.noMore = true; else lazy.current.emptyUntil = Date.now() + 60_000; return 0; }
    const n0 = bars.current.length; bars.current = mergeByTime(older, bars.current); return bars.current.length - n0;
  };
  const lazyLoad = (from: number) => {
    const L = lazy.current;
    if (rplRef.current.on || xRef.current.bt() || mode !== 'strategy' || barsKey.current !== sel.current || lazyDecision({ ...L, from, n: bars.current.length }, Date.now()) !== 'fetch') return;
    const key = sel.current; L.loading = true; setStatus(tr('Loading past bars…'));
    const wd = setTimeout(() => { L.loading = false; }, 8000);   // retry possible after 8 seconds even if the answer stalls
    historyOnce(key).then(added => {
      clearTimeout(wd);
      if (added <= 0) { L.loading = false; if (added === 0) setStatus(L.noMore ? tr('No past bars on this exchange') : tr('No past bars — retrying in 60 seconds')); return; }
      L.restoring = true;
      try { render(false, added); } finally { setTimeout(() => { L.restoring = false; L.loading = false; }, 0); }
      setStatus(tr('+{n} bars (total {total})', { n: added, total: bars.current.length }));
    }).catch(e => { clearTimeout(wd); L.loading = false; setStatus(tr('Past bars failed (drag to retry): {why}', { why: e.message })); });
  };
  const lazyRef = useRef(lazyLoad); lazyRef.current = lazyLoad;
  (window as any).__appChart = { bars: () => bars.current, sel: () => sel.current, lazy: (f: number) => lazyRef.current(f), range: () => V.current?.chart().timeScale().getVisibleLogicalRange(), V: () => V.current };   // for the interaction check (scripts/app_chart_check.py)   // the chart subscribes once at first → always the latest function

  const jumpTo = async (ts: number) => {
    const key = sel.current;
    // fetch past bars only when the drawn bars belong to the current selection (or its backtest bars) — on a screen that failed to get the new symbol's bars, the new symbol's past bars were prepended to the old symbol's (batch 3 review round 2 B-2)
    for (let k = 0; k < 12 && (barsKey.current === key || barsKey.current === key + '|bt') && bars.current.length && utcSec(bars.current[0].t) > ts; k++) {
      try { const a = await historyOnce(key); if (a <= 0) break; render(false, a); } catch (e: any) { setStatus(tr('Could not get the bars for that time — moved to the nearest: {why}', { why: e.message })); break; }
    }
    if (sel.current !== key || !V.current) return;
    const i = bars.current.findIndex(b => utcSec(b.t) >= ts);
    const at = i < 0 ? bars.current.length - 1 : i;
    V.current.chart().timeScale().setVisibleLogicalRange({ from: at - 60, to: at + 30 });
  };

  // replay: data unchanged, only the visible range moves (/tv rpl*)
  const rplSaved = useRef<any>(null), rplWas = useRef(false);
  // trades up to the time the cursor bar ends (just before the next bar's start; all of them on the last bar) — cutting at the bar's start hides trades that ended inside that bar even after playing to the end (W-5)
  const rplCut = () => {
    const r = rplRef.current, b = bars.current; if (!r.on || !b.length) return null;
    const hi = Math.min(r.idx, b.length - 1);
    return { cur: hi + 1 < b.length ? utcSec(b[hi + 1].t) - 1 : Infinity, f: utcSec(b[Math.max(0, hi - 92)].t) };
  };
  useEffect(() => {
    if (!V.current) return;
    V.current.setLegendBar(rpl.on ? rpl.idx : null);      // the header's open·high·low·close = the cursor bar (it used to show the current bar even during replay)
    if (!rpl.on) {      // after ending, the overlay goes back to the full range (round 4 C-10) — doing it in the button let a not-yet-run playback effect cut it again (W-3)
      if (rplWas.current) { rplWas.current = false; if (xRef.current.srOn()) xRef.current.srApply(); }
      return;
    }
    rplWas.current = true;
    const ts = V.current.chart().timeScale();
    lazy.current.restoring = true;
    try { ts.setVisibleLogicalRange(replayRange(rpl.idx, bars.current.length)); } finally { setTimeout(() => { lazy.current.restoring = false; }, 0); }
    if (xRef.current.srOn()) xRef.current.srApply();   // reveal trades only up to the cursor (rplCut)
    if (!rpl.playing) return;
    const h = setTimeout(() => setRpl(r => (r.idx >= bars.current.length - 1 ? { ...r, playing: false } : { ...r, idx: r.idx + 1 })), RPL_MS);
    return () => clearTimeout(h);
  }, [rpl]);
  const rplToggle = () => {
    if (rpl.on) {
      setRpl({ on: false, idx: 0, playing: false });
      try { if (rplSaved.current) V.current.chart().timeScale().setVisibleLogicalRange(rplSaved.current); } catch { /* range restore failure ignored */ }
      return;
    }
    if (!bars.current.length || !V.current) return;
    try { rplSaved.current = V.current.chart().timeScale().getVisibleLogicalRange(); } catch { rplSaved.current = null; }
    setRpl({ on: true, idx: replayStart(bars.current.length), playing: true });
  };

  const x = useExtras({ V, bars, sel, barsKey, mode, strat, coin, coins, ex, interval: barItv.current || tf, split,
    reload: () => { lazy.current.restoring = false; loadRef.current(true); }, setStatus, rplCut, symbol: () => names.current[symOf] || '' });
  const xRef = useRef(x); xRef.current = x;

  // Esc = close menus and settings
  useEffect(() => {
    const f = (e: KeyboardEvent) => { if (e.key === 'Escape' && !(e.target as HTMLElement).closest('input[type=number],input[type=text],select,textarea')) { setMenu(false); setEdit(null); xRef.current.closeMag(); if (V.current) V.current.setDrawMode(null); } };
    addEventListener('keydown', f); return () => removeEventListener('keydown', f);
  }, []);

  // bottom panel
  const { data: posd, error: posErr } = useQuery({ queryKey: ['tvpos'], queryFn: () => chartData.positions().then(okOrThrow), refetchInterval: 15_000 });
  const watch = mode === 'free' ? [coin] : coins;
  const { data: quotes, error: quoteErr } = useQuery({
    queryKey: ['tvq', watch.join(','), ex], enabled: watch.length > 0 && !!ex, refetchInterval: 60_000,
    queryFn: () => chartData.quotes(watch, ex).then(okOrThrow),
  });
  const q: Record<string, { price?: number; chg_pct?: number }> = Object.fromEntries((quotes?.quotes || []).map((x: any) => [x.coin, x]));
  const { data: trd, error: trdErr } = useQuery({
    queryKey: ['tvtrades', strat, coin], enabled: mode === 'strategy' && !!strat && !!coin,
    queryFn: () => chartData.trades(strat, coin, 200).then(okOrThrow),
  });
  const trades: any[] = (trd?.trades || []).slice().reverse();
  const since = trades.filter(t => (t.closed_at || (isBotOrder(t) ? t.opened_at : '') || '') >= '2026-11-21');   // same basis as the engine screen's default period (since isolation) — order rows (stock rebalancing) by order date
  const tot = since.some(t => t.closed_at && t.pnl_usd == null) ? null : since.reduce((s, t) => s + +(t.pnl_usd ?? 0), 0);      // if any exit has unknown P&L, the total is unknown too. Remaining nulls are order rows (which have no P&L)
  const ordersOnly = trades.length > 0 && trades.every(isBotOrder);      // strategy with orders only — no '+0' P&L total and no 'Exit' (12-24 review O2)

  const openPosition = (p: any) => {
    const c = coinOf(p.symbol), sk = stratForEngine(p.engine || '', Object.keys(strats));
    const ts = p.opened_at ? utcSec(p.opened_at) : null;
    setMode('strategy'); setTab('trades');
    if ((sk && sk !== strat) || c !== coin) { pendingJump.current = { of: `${sk || strat}|${c}`, at: ts }; setExtra(c); if (sk) setStrat(sk); setCoin(c); }
    else if (ts != null) jumpTo(ts);
  };
  const clickTrade = (i: number) => {
    const t = trades[i], ser = V.current?.priceSeries(); if (!t || !ser) return;
    dropLines(selLines.current);
    selLines.current = !barsKey.current.startsWith(symOf + '|') ? [] : [      // not drawn on a screen still showing the previous symbol's bars
      ...(t.entry_price != null ? [[ser, ser.createPriceLine({ price: +t.entry_price, color: '#58a6ff', lineWidth: 1, lineStyle: 2, axisLabelVisible: true, title: isBotOrder(t) ? orderWord(t) : tr('Entry') })] as PLine] : []),
      ...(t.exit_price != null ? [[ser, ser.createPriceLine({ price: +t.exit_price, color: '#f0b90b', lineWidth: 1, lineStyle: 2, axisLabelVisible: true, title: tr('Exit') })] as PLine] : []),
    ];
    setSelTrade(tradeKey(t)); jumpTo(utcSec(t.closed_at || t.opened_at));
  };

  // drag the bottom panel's height (same key as /tv)
  const [dockH, setDockH] = useState(() => +(store.getItem('tv_bottom_h') || 0) || 220);
  const drag = useRef<{ y: number; h: number } | null>(null);
  const clampH = (h: number) => Math.max(90, Math.min(innerHeight * 0.7, h));

  const setShow = (k: string, on: boolean) => setInd(s => ({ ...s, show: { ...s.show, [k]: on } }));
  const onStrat = (k: string) => {
    setStrat(k); const p = presetFor(k, strats[k]);
    const sym = split ? '' : barsKey.current.startsWith(symOf + '|') ? names.current[symOf] : preset.current?.split('|')[1];      // switching strategy again before bars arrive keeps the symbol viewed before. The premium split was showing its own symbol, so there is no previous symbol
    preset.current = p && sym ? `${k}|${sym}` : null;
    if (p) { notUser.current = true; setInd(s => ({ ...s, show: applyPreset(s.show, PRESETS[p]) })); }
  };
  const editDef = IND_DEFS.find(d => d.k === edit);

  return (
    <div className="chartpage">
      <div className="ctool">
        <span className="seg">
          <button className={mode === 'strategy' ? 'on' : ''} onClick={() => setMode('strategy')}>{tr('Strategy')}</button>
          <button className={mode === 'free' ? 'on' : ''} onClick={() => setMode('free')}>{tr('Free')}</button>
        </span>
        {mode === 'strategy' ? (
          <select value={strat} onChange={e => onStrat(e.target.value)} aria-label={tr('Strategy')}>
            {Object.entries(strats).filter(([, m]) => m.operating !== false).map(([k]) => <option key={k}>{k}</option>)}
            <optgroup label={tr('Inactive (view only)')}>
              {Object.entries(strats).filter(([, m]) => m.operating === false).map(([k]) => <option key={k} value={k}>{tr('{k} (inactive)', { k })}</option>)}
            </optgroup>
          </select>
        ) : null}
        <select value={coin} onChange={e => setCoin(e.target.value)} aria-label={tr('Symbol')}>
          {(mode === 'free' ? freeSyms?.symbols || [coin] : coins).map((c: string) => <option key={c}>{c}</option>)}
        </select>
        <select value={ex} onChange={e => setEx(e.target.value)} disabled={mode === 'strategy' && !!meta.exchange_locked} aria-label={tr('Exchange')}>
          {exOpts.map(x => <option key={x} value={x}>{ko(x)}</option>)}
        </select>
        <span className="seg">
          {TFS.map(([v, l]) => <button key={v} className={tf === v ? 'on' : ''} disabled={split} title={split ? tr('Kimp split is fixed to daily bars') : ''} onClick={() => setTf(v)}>{tr(l)}</button>)}
        </span>
        <select value={iv} onChange={e => setIv(+e.target.value)} aria-label={tr('Refresh')}>
          <option value={0}>{tr('Refresh off')}</option><option value={5}>{tr('{n} s', { n: 5 })}</option><option value={10}>{tr('{n} s', { n: 10 })}</option><option value={30}>{tr('{n} s', { n: 30 })}</option>
        </select>
        <button id="addInd" disabled={split} className={menu ? 'on' : ''} onClick={() => setMenu(m => !m)}>{tr('＋Indicator')}</button>
        <select value="" onChange={e => { const p = PRESETS[e.target.value]; if (p) whole.current = true; if (p) setInd(s => ({ ...s, show: applyPreset(s.show, p) })); }} aria-label={tr('Preset')}>
          <option value="">{tr('Preset')}</option>{Object.keys(PRESETS).map(k => <option key={k}>{k}</option>)}
        </select>
        <select value={ind.chartType} onChange={e => setInd(s => ({ ...s, chartType: e.target.value }))} aria-label={tr('Bar type')}>
          <option value="candle">{tr('Candles')}</option><option value="ha">{tr('Heikin-Ashi')}</option><option value="line">{tr('Line')}</option>
        </select>
        <button className={ind.logScale ? 'on' : ''} onClick={() => setInd(s => ({ ...s, logScale: !s.logScale }))}>{tr('Log')}</button>
        <span className="seg" aria-label={tr('Drawing')} style={split ? { display: 'none' } : undefined}>
          {DRAW_TOOLS.filter(d => d.group === 'main' || moreTools || drawMode === d.k).map(d => <button key={d.k} id={`draw-${d.k}`} title={tr(d.title)}
            className={drawMode === d.k ? 'on' : ''} onClick={() => V.current?.setDrawMode(d.k)}>{d.label}</button>)}
          <button id="draw-more" title={moreTools ? tr('Collapse drawing tools') : tr('More drawing tools')} onClick={() => setMoreTools(v => !v)}>{moreTools ? '‹' : '…'}</button>
          <button id="draw-alert" title={tr('Price alert — click a price on the chart to save it (Discord when reached)')} className={drawMode === 'alert' ? 'on' : ''} onClick={() => V.current?.setDrawMode('alert')}>🔔</button>
          <button title={tr('Clear all drawings')} onClick={() => V.current?.clearDraw()}>🗑</button>
        </span>
        <button id="rplBtn" disabled={split} className={rpl.on ? 'on' : ''} onClick={rplToggle} title={tr('Replay on/off')}>⏯ {tr('Replay')}</button>
        {x.toolbar}
        <span ref={measure} className="muted" />
        {stratErr ? <span className="down">{stratErr}</span> : null}
        {mode === 'strategy' && meta.error ? <span className="down">{tr('Could not read this strategy\'s symbol list — {why}', { why: meta.error })}</span> : null}
        {mode === 'free' && (symErr || freeSyms?.symbols_error) ? <span className="down">{tr('Could not read the symbol list — {why}', { why: symErr?.message ?? freeSyms.symbols_error })}</span> : null}
        {drawErr ? <span className="down">{drawErr}</span> : null}
        {indErr ? <span className="down">{tr('Indicator computation failed — {why}', { why: indErr })}</span> : null}
        <span className="muted cstatus">{status}</span>
      </div>
      <div className="chips" style={split ? { display: 'none' } : undefined}>
        {IND_DEFS.filter(d => ind.show[d.k]).map(d => (
          <span key={d.k} className="chip" data-k={d.k}>{tr(d.name)}
            {d.ps.length ? <b {...press(() => setEdit(d.k))} title={tr('Settings')} aria-label={tr('{name} settings', { name: tr(d.name) })}>⚙</b> : null}
            <b {...press(() => setShow(d.k, false))} title={tr('Remove')} aria-label={tr('Remove {name}', { name: tr(d.name) })}>✕</b>
          </span>))}
      </div>
      {menu ? (
        <div className="pop" id="indMenu">
          {IND_DEFS.map(d => <label key={d.k}><input type="checkbox" checked={!!ind.show[d.k]} onChange={e => setShow(d.k, e.target.checked)} /> {tr(d.name)}</label>)}
        </div>) : null}
      {editDef ? (
        <div className="pop" id="indEdit">
          <h4>{tr('{name} settings', { name: tr(editDef.name) })}</h4>
          {editDef.ps.map(p => (
            <label key={p.p} className="prow">{tr(p.l)}
              {p.sel ? (
                <select value={String(ind.cfg[p.p])} onChange={e => setInd(s => ({ ...s, cfg: { ...s.cfg, [p.p]: e.target.value } }))}>{p.sel.map(o => <option key={o}>{o}</option>)}</select>
              ) : (
                <input type="number" min={p.min} max={p.max} step={p.step} defaultValue={String(ind.cfg[p.p])}
                  onChange={e => { const v = parseFloat(e.target.value); if (!isNaN(v)) setInd(s => ({ ...s, cfg: { ...s.cfg, [p.p]: v } })); }} />
              )}
            </label>))}
          <div><button onClick={() => setEdit(null)}>{tr('Close')}</button></div>
        </div>) : null}
      <div className={split ? 'cmain nosside' : 'cmain'}>
        <div className="cstage">
          <div ref={box} className="cprice" id="pPrice" style={{ visibility: split ? 'hidden' : 'visible' }} />
          {split && ready ? <SplitView strat={strat} coin={coin} iv={iv} onStatus={setStatus} /> : null}
          <div ref={legend} className="clegend" />
          <div ref={objtree} className="cobjtree" />
          <div ref={drawEdit} className="pop drawedit" style={{ display: 'none' }} />
          {rpl.on ? (
            <div className="rplhud">▶ {tr('Replay')} <b>{Math.min(rpl.idx + 1, bars.current.length)}</b> / {bars.current.length}
              <button title={tr('One bar')} onClick={() => setRpl(r => ({ ...r, playing: false, idx: Math.min(r.idx + 1, bars.current.length - 1) }))}>⏭</button>
              <button id="rplPlay" title={tr('Play/pause')} onClick={() => setRpl(r => ({ ...r, playing: !r.playing }))}>{rpl.playing ? '⏸' : '▶'}</button>
              <button title={tr('End')} onClick={rplToggle}>✕</button>
            </div>) : null}
        </div>
        <aside className="cside panel" style={split ? { display: 'none' } : undefined}>
          {mode === 'strategy' && meta.operating !== false ? <Link to="/" className="muted" title={tr('The values the engine actually compared at its last decision — this screen does not recompute the conditions')}>{tr('Entry conditions → Board \'Why no entry\'')}</Link> : null}
          {mode === 'strategy' && pos && !pos.err && x.srOn() ? <div className="muted">{tr('The holding values below are the last ones read — not refreshed during the overlay')}</div> : null}
          {mode === 'strategy' && pos ? (pos.err ? <div className="down">{tr('Could not read trades and holdings — {why}', { why: srv(pos.err).slice(0, 80) })}</div> : pos.ps.length ? pos.ps.map((p, i) => {
            const u = posPnlPct(p, pos.last), lng = p.side === 'long';
            return (
              <div key={i} className="cpos">
                <b className={lng ? 'up' : 'down'}>{tr('{side} holding now', { side: lng ? tr('long') : tr('short') })}</b> · {p.opened_at ? tr('entered {when} ({hold})', { when: ex === 'equity' ? dayOnly(p.opened_at) : kstShort(p.opened_at), hold: holdTxt(p.opened_at, undefined, ex === 'equity') }) : ''}
                <div>{tr('Entry price')} {fmtPx(p.entry_price)} · {sizeText(p.size_usd)}</div>
                {p.error ? <div className="down">{tr('Part of the holding record unreadable — {why}', { why: p.error })}</div> : null}
                {p.price_error ? <div className="down">{tr('Could not get the current price — {why}', { why: p.price_error })}</div> : null}
                {u != null ? <div>{tr('Now')} <b className={pnlClass(u)}>{pnlText(u, p.size_usd == null ? null : u / 100 * p.size_usd)}</b></div> : null}
                {p.sl_price || p.tp_price ? <div className="muted">{tr('Stop')} {fmtPx(p.sl_price)} / {tr('Target')} {fmtPx(p.tp_price)}</div> : null}
                {stopText(p, p.sl_price, p.mark !== undefined ? p.mark : pos.last) ? <div className="muted" title={tr('Before fees and funding')}>{tr('To stop')} {stopText(p, p.sl_price, p.mark !== undefined ? p.mark : pos.last)}</div> : null}
              </div>);
          }) : <div className="muted">{tr('No bot positions')}</div>) : null}
          {x.side}
          {mode === 'strategy' && pos && pos.realized != null ? <div className="muted">{tr('Realised P&L (since isolation)')} {usd(pos.realized)}</div> : null}
        </aside>
      </div>
      <div className="cgrip" onPointerDown={e => { drag.current = { y: e.clientY, h: dockH }; (e.target as HTMLElement).setPointerCapture(e.pointerId); }}
        onPointerMove={e => { if (drag.current) setDockH(clampH(drag.current.h + drag.current.y - e.clientY)); }}
        onPointerUp={() => { drag.current = null; store.setItem('tv_bottom_h', String(dockH)); }}
        onDoubleClick={() => { setDockH(220); store.removeItem('tv_bottom_h'); }} title={tr('Drag to resize · double-click for the default')} />
      <div className="cdock" style={{ height: dockH }}>
        <div className="seg">
          <button className={tab === 'pos' ? 'on' : ''} onClick={() => setTab('pos')}>{tr('Positions')} {posd?.positions?.length ? `(${posd.positions.length})` : ''}</button>
          <button className={tab === 'watch' ? 'on' : ''} onClick={() => setTab('watch')}>{tr('Watchlist')}</button>
          <button className={tab === 'trades' ? 'on' : ''} onClick={() => setTab('trades')}>{ordersOnly ? tr('Orders {n} · {m} since isolation', { n: trades.length, m: since.length }) : trades.length ? tr('Trades {n} · {m} since isolation {pnl}', { n: trades.length, m: since.length, pnl: tot == null ? tr('P&L unknown') : signed(tot, 0) }) : tr('Trades') + ' '}</button>
        </div>
        <div className="tscroll">
          {tab === 'pos' && posErr ? <div className="down">{tr('Holdings refresh failed — {state} ({why})', { state: posd ? tr('below is the last list read') : tr('not read yet'), why: srv(String(posErr.message)).slice(0, 80) })}</div> : null}
          {tab === 'pos' && posd?.positions_error ? <div className="down">{tr('Some holdings unreadable — {why}', { why: posd.positions_error })}</div> : null}
          {tab === 'pos' ? ((posd?.positions || []).length ? (
            <table><thead><tr><th>{tr('Symbol')}</th><th>{tr('Side · entry')}</th><th>{tr('Now')}</th></tr></thead><tbody>
              {posd.positions.map((p: any) => {
                const c = coinOf(p.symbol), u = posPnlPct(p, q[c]?.price);
                return (
                  <tr key={p.position_id} className="clickable" title={tr('Click = jump to the entry on the chart')} onClick={() => openPosition(p)}>
                    <td><b>{c}</b> <span className="muted">{(p.engine || '').slice(0, 22)}</span></td>
                    <td><span className={p.side === 'long' ? 'up' : 'down'}>{p.side === 'long' ? tr('long') : p.side === 'short' ? tr('short') : p.side}</span> <span className="muted">{p.opened_at ? `${p.exchange === 'equity' ? dayOnly(p.opened_at) : kstShort(p.opened_at)} · ${holdTxt(p.opened_at, undefined, p.exchange === 'equity')}` : ''}</span></td>
                    <td>{u == null ? <span className="muted">{sizeText(p.size_usd)}</span> : <b className={pnlClass(u)}>{pnlText(u, null)}</b>}</td>
                  </tr>);
              })}</tbody></table>) : posErr && !posd ? null : <div className="muted">{posd ? tr('No open positions') : tr('Loading holdings…')}</div>) : null}
          {tab === 'watch' && quoteErr ? <div className="down">{quotes ? tr('Could not read prices — below are the last values read ({why})', { why: srv(String(quoteErr.message)).slice(0, 80) }) : tr('Could not read prices — ({why})', { why: srv(String(quoteErr.message)).slice(0, 80) })}</div> : null}
          {tab === 'watch' ? (
            <table><thead><tr><th>{tr('Symbol')}</th><th>{tr('Price')}</th><th>24h</th></tr></thead><tbody>
              {watch.map(c => (
                <tr key={c} className={c === coin ? 'sel' : ''} {...keys(() => setCoin(c))}>
                  <td><b>{c}</b></td><td>{q[c]?.price != null ? Number(q[c].price).toLocaleString(undefined, Number(q[c].price) < 1 ? { maximumSignificantDigits: 6 } : undefined) : quotes?.errors?.[c] ? <span className="down" title={srv(quotes.errors[c])}>{tr('unreadable')}</span> : ''}</td>{/* below 1, 6 significant digits — the default (3 decimals) wrote 0.28567 as 0.286 and anything under 0.0005 as 0 (N-2) */}
                  <td className={pnlClass(q[c]?.chg_pct)}>{q[c]?.chg_pct != null ? `${signed(q[c].chg_pct!, 2)}%` : ''}</td>
                </tr>))}</tbody></table>) : null}
          {tab === 'trades' && mode === 'strategy' && trdErr ? <div className="down">{tr('Could not read trades — {why}', { why: srv(String(trdErr.message)).slice(0, 80) })}</div> : null}
          {tab === 'trades' ? (mode !== 'strategy' ? <div className="muted">{tr('Shown in strategy mode')}</div> : trades.length ? (
            <table><thead><tr><th>{ordersOnly ? tr('Order') : tr('Exit')}</th><th>{tr('Side')}</th><th>{ordersOnly ? tr('Fill price') : tr('Entry price')}</th><th>{tr('Exit price')}</th><th>{tr('P&L')}</th></tr></thead><tbody>
              {trades.map((t, i) => (
                <tr key={i} className={selTrade === tradeKey(t) ? 'sel' : ''} {...keys(() => clickTrade(i))} title={`${reasonKo(t.reason || null)} · ${sizeText(t.size_usd)}`}>
                  <td className="muted">{t.closed_at ? kstShort(t.closed_at) : isBotOrder(t) && t.opened_at ? dayOnly(t.opened_at) : ''}</td>
                  <td>{isBotOrder(t) ? orderWord(t) : ko(t.side)}</td>
                  <td>{fmtPx(t.entry_price)}</td><td>{fmtPx(t.exit_price)}</td>
                  {isBotOrder(t) ? <td className="muted" title={tr('A single order (rebalancing) — no matching exit record or per-trade P&L')}>—</td>
                    : <td className={pnlClass(t.pnl_usd)}>{t.pnl_usd == null ? tr('unknown') : signed(+t.pnl_usd, 2)}</td>}
                </tr>))}</tbody></table>) : trdErr ? null : <div className="muted">{trd ? tr('No trades') : tr('Loading trades…')}</div>) : null}
        </div>
      </div>
      {x.modal}
    </div>
  );
}
