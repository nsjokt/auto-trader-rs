// Kimp split view (/tv drawSplit·splitLazy): three charts — Upbit and Binance bars + kimp % — time axes aligned, fixed to daily bars.
import { useEffect, useRef, useState } from 'react';
import { lazyDecision, mergeByTime, utcSec } from '../chart/model';

/* eslint-disable @typescript-eslint/no-explicit-any */
type O = { t: string; o: number; h: number; l: number; c: number };
type K = { t: string; kimp: number };
import { chartData } from '../chart/data';
import { signed } from '../lib/format';
import { srv, t as tr } from '../i18n';
const cd = (o: O[]) => o.map(x => ({ time: utcSec(x.t), open: x.o, high: x.h, low: x.l, close: x.c }));
/** Kimp pane header — if kimp could not be computed for lack of bars at the same time, it says so instead of 0 (one exchange's bars failed, 12-24 review O6). */
export const kimpLabel = (ks: K[], fx: number | null, nUp: number, nBn: number) => {
  if (!ks.length) return tr('Could not compute — no bars at the same time on both exchanges, or no FX rate for that time (Upbit {up} bars · Binance {bn} bars)', { up: nUp, bn: nBn });
  const kc = +ks[ks.length - 1].kimp;
  return tr('Now {k}% · {fx} (past bars use that day\'s FX rate)', { k: signed(kc, 3), fx: fx == null ? tr('latest FX rate unknown') : tr('latest FX rate {fx} KRW', { fx: (+fx).toFixed(1) }) });
};
const CS = { upColor: '#26a69a', downColor: '#ef5350', borderVisible: false, wickUpColor: '#26a69a', wickDownColor: '#ef5350' };

export default function SplitView({ strat, coin, iv, onStatus }: { strat: string; coin: string; iv: number; onStatus: (s: string) => void }) {
  const up = useRef<HTMLDivElement>(null), bn = useRef<HTMLDivElement>(null), kp = useRef<HTMLDivElement>(null);
  const C = useRef<any>(null);
  const D = useRef({ up: [] as O[], bn: [] as O[], k: [] as K[], key: '', label: '', loading: false, emptyUntil: 0, restoring: false });
  const [label, setLabel] = useState(''), [fxErr, setFxErr] = useState('');
  const key = `${strat}|${coin}`;

  const paint = () => { const c = C.current, d = D.current; [[c.sUp, d.up], [c.sBn, d.bn]].forEach(([s, b]) => { if (b.length) window.ChartView.fitPrice(s, b[b.length - 1].c); }); c.sUp.setData(cd(d.up)); c.sBn.setData(cd(d.bn)); c.sK.setData(d.k.map(x => ({ time: utcSec(x.t), value: x.kimp }))); };
  const widths = () => {   // match the three charts' price-scale widths so the same time lands on the same x
    const cs = [C.current.cUp, C.current.cBn, C.current.cK]; let mx = 0;
    cs.forEach(c => { try { mx = Math.max(mx, c.priceScale('right').width()); } catch { /* ignored — the width match is only alignment */ } });
    if (mx) cs.forEach(c => c.priceScale('right').applyOptions({ minimumWidth: mx }));
  };

  const lazy = (from: number) => {
    const d = D.current;
    if (!C.current || d.restoring || lazyDecision({ loading: d.loading, noMore: false, emptyUntil: d.emptyUntil, from, n: d.up.length }, Date.now()) !== 'fetch') return;
    const k = d.key, [st, co] = k.split('|'), n0 = d.up.length; d.loading = true; onStatus(tr('Loading past bars…'));
    const wd = setTimeout(() => { if (k === D.current.key) d.loading = false; }, 8000);
    chartData.split(st, co, utcSec(d.up[0].t) * 1000).then(r => {
      clearTimeout(wd);
      if (k !== D.current.key) return;   // the coin changed meanwhile — leave the new coin's progress state alone
      if (r.error) { d.loading = false; onStatus(tr('Past bars failed (drag to retry): {why}', { why: r.error })); return; }
      const sv = C.current.cUp.timeScale().getVisibleLogicalRange();
      d.up = mergeByTime(r.upbit.ohlcv, d.up); d.bn = mergeByTime(r.binance.ohlcv, d.bn); d.k = mergeByTime(r.kimp_series || [], d.k);
      const added = d.up.length - n0;
      if (added <= 0) { d.loading = false; d.emptyUntil = Date.now() + 60_000; onStatus(tr('No past bars — retrying in 60 seconds')); return; }
      d.restoring = true;
      try { paint(); if (sv) C.current.cUp.timeScale().setVisibleLogicalRange({ from: sv.from + added, to: sv.to + added }); }
      finally { setTimeout(() => { d.restoring = false; d.loading = false; }, 0); }
      onStatus(tr('+{n} bars (Upbit {up} · Binance {bn})', { n: added, up: d.up.length, bn: d.bn.length }));
    }).catch(e => { clearTimeout(wd); if (k === D.current.key) { d.loading = false; onStatus(tr('Failed: {why}', { why: e.message })); } });
  };
  const lazyRef = useRef(lazy); lazyRef.current = lazy;

  useEffect(() => {
    const CV = window.ChartView;
    const cUp = CV.mkChart(up.current), cBn = CV.mkChart(bn.current), cK = CV.mkChart(kp.current);
    C.current = { cUp, cBn, cK, sUp: CV.addCandle(cUp, CS), sBn: CV.addCandle(cBn, CS),
      sK: CV.addArea(cK, { lineColor: '#bf5af2', topColor: 'rgba(191,90,242,0.3)', bottomColor: 'rgba(191,90,242,0.02)', lineWidth: 2, priceLineVisible: false }) };
    CV.sync([cUp, cBn, cK]);
    cUp.timeScale().subscribeVisibleLogicalRangeChange((r: any) => { if (r) lazyRef.current(r.from); });
    (window as any).__appSplit = { k: () => D.current.key, n: () => D.current.up.length, range: (f: number, t: number) => cUp.timeScale().setVisibleLogicalRange({ from: f, to: t }) };
    return () => { [cUp, cBn, cK].forEach(c => c.remove()); C.current = null; };
  }, []);

  useEffect(() => {
    let live = true;   // review front #5: so a late answer for the old coin does not overwrite the new coin's screen (comparing the same closure value was always false)
    // if the new symbol cannot be read, the three charts keep the previous symbol — even 'Now +x%' under the new symbol's name (12-24 review round 3 P5). If the first symbol opened fails, nothing is drawn (key is empty)
    const fail = (m: string) => {
      if (!live) return;
      const old = !!D.current.key && D.current.key !== key;
      onStatus(old ? tr('Failed: {why} — the bars and kimp drawn now belong to the previous symbol', { why: m }) : tr('Failed: {why}', { why: m }));
      setLabel(D.current.key === key ? D.current.label : old ? tr('Previous symbol\'s values (new symbol unreadable)') : tr('Could not read'));      // back on the same symbol after visiting another, what is drawn is its own (F9)
    };
    const load = () => chartData.split(strat, coin).then(r => {
      if (!live || !C.current) return;
      if (r.error) { fail(r.error); return; }
      const d = D.current, isNew = d.key !== key;
      const sv = isNew ? null : C.current.cUp.timeScale().getVisibleLogicalRange();
      if (isNew) Object.assign(d, { up: r.upbit.ohlcv, bn: r.binance.ohlcv, k: r.kimp_series || [], key, emptyUntil: 0, loading: false, restoring: false });
      else { d.up = mergeByTime(d.up, r.upbit.ohlcv); d.bn = mergeByTime(d.bn, r.binance.ohlcv); d.k = mergeByTime(d.k, r.kimp_series || []); }
      paint();
      if (isNew) C.current.cUp.timeScale().fitContent(); else if (sv) C.current.cUp.timeScale().setVisibleLogicalRange(sv);
      requestAnimationFrame(widths);
      setLabel(d.label = kimpLabel(r.kimp_series || [], r.fx_rate, r.upbit.ohlcv.length, r.binance.ohlcv.length));
      setFxErr(r.kimp_error ?? '');
      onStatus(tr('Upbit {up} · Binance {bn} · daily bars', { up: d.up.length, bn: d.bn.length }));
    }).catch(e => fail(e.message));
    load();
    const h = iv > 0 ? setInterval(load, iv * 1000) : undefined;
    return () => { live = false; clearInterval(h); };
  }, [key, iv]);   // eslint-disable-line react-hooks/exhaustive-deps

  return (
    <div className="split">
      <div className="muted">{tr('Upbit (KRW)')}</div><div ref={up} className="spane" />
      <div className="muted">{tr('Binance (USDT)')}</div><div ref={bn} className="spane" />
      <div className="muted">{tr('Kimp %')} — {label}{fxErr && <span className="down"> · {srv(fxErr)}</span>}</div><div ref={kp} className="spane small" />
    </div>
  );
}
