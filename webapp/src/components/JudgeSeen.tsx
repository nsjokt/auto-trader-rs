// The data one decision saw at the time — drawn from stored snapshots only (not current quotes). No P&L is shown.
import { msg, srv, t } from '../i18n';
import { useQuery } from '@tanstack/react-query';
import { CandlestickSeries, createChart, createSeriesMarkers, type CandlestickData, type Time } from 'lightweight-charts';
import { useEffect, useRef } from 'react';
import { getSeen, type Seen, type SeenFrame } from '../api';
import { ko } from '../board/lib';
import { cycleShort, factRows, indRows, secLabel, seenBars, seenRange } from '../lib/judge';
import { kst } from '../lib/time';
import { BASE, CANDLES } from './chartModel';
import Lost from './Lost';
import Modal from './Modal';

const TF = { '4h': msg('4-hour bars'), '1d': msg('daily bars'), '1w': msg('weekly bars') };

function SeenChart({ f }: { f: SeenFrame }) {
  const box = useRef<HTMLDivElement>(null), n = f.bars.length;
  useEffect(() => {
    if (!box.current) return;
    const fmt = (t: Time) => secLabel(t as number, f.tf !== '4h');
    const c = createChart(box.current, { ...BASE, timeScale: { ...BASE.timeScale, tickMarkFormatter: fmt }, localization: { timeFormatter: fmt } });
    const s = c.addSeries(CandlestickSeries, CANDLES);
    s.setData(seenBars(f) as CandlestickData[]);
    createSeriesMarkers(s, [{ time: f.bars[n - 1][0] as Time, position: 'aboveBar', color: '#58a6ff', shape: 'arrowDown', text: t('decision') }]);
    c.timeScale().setVisibleLogicalRange(seenRange(n));
    return () => c.remove();
  }, [f, n]);
  const day = (i: number) => secLabel(f.bars[i][0], f.tf !== '4h');
  return <div ref={box} className="jmini" role="img" aria-label={t('{n} {bars}, from {from} to {to}. Last close {close}. Arrow = the bar right before the decision', { bars: t(TF[f.tf]), n, from: day(0), to: day(n - 1), close: f.bars[n - 1][4] })} />;
}

const Rows = ({ rows }: { rows: [string, string][] }) => <>{rows.map(([k, v]) => <div key={k} className="ctxrow"><span>{k}</span><b>{v}</b></div>)}</>;

function Body({ d, us }: { d: Seen; us: boolean }) {
  const x = d.decision;
  return <>
    <div>{x ? <><b className={x.direction === 'long' ? 'up' : x.direction === 'short' ? 'down' : 'muted'}>{ko(x.direction)}</b> <span className="muted">{x.direction === 'flat' ? '' : `${ko(x.mode)} · `}{t('confidence {c}', { c: x.confidence ?? '—' })}</span><div className="jwhy" translate={x.reason ? 'no' : undefined}>{x.reason || t('No reason written')}</div></>
      : <span className="down">{t('No decision for this symbol in this cycle')} — {srv(d.failure)}</span>}</div>
    <div className="muted">{t('Data as of')} {d.asof ? `${kst(d.asof)} KST` : t('unknown')} · {t('saved at the time, not current quotes')}</div>
    <div className="jcards">{d.frames.map(f => (
      <div key={f.tf} className="jcard"><b>{t(TF[f.tf])}</b> <span className="muted">{t('{n} bars', { n: f.bars.length })}</span>
        {f.error ? <Lost what={t(TF[f.tf])} why={f.error} /> : <SeenChart f={f} />}
        {f.ind && <><div className="muted">{t('The values below were not shown to the model — computed from these bars only, so they may differ slightly from the chart screen')}</div><Rows rows={indRows(f.ind)} /></>}
        <Lost what={t('Indicators')} why={f.ind_error} />
      </div>))}</div>
    <div><b>{d.shown ? t('Numbers seen alongside') : t('Numbers received')}</b><Rows rows={factRows(d, us)} /></div>
    {d.also.length > 0 && <div className="muted">{t('The model also saw (not shown here)')}: {d.also.map(srv).join(' · ')}</div>}
    <div><b>{t('Sources not received')}</b> {d.missing == null ? <Lost what={t('List of sources not received')} why={t('no such field in the snapshot')} /> : d.missing.length === 0 ? <span className="muted">{t('none')}</span> : <Rows rows={d.missing.map(([k, v]) => [srv(k), srv(v)])} />}</div>
    {d.news == null ? <Lost what={t('News headlines')} why={t('no such field in the snapshot')} /> : <details open={d.news.length <= 10}><summary><b>{t('{n} news headlines', { n: d.news.length })}</b></summary>
      {d.news.map((n, i) => <div key={i} className="jrow">{n.title ? <span translate="no">{n.title}</span> : t('no title')} <span className="muted">{n.source ?? t('source unknown')} · {n.published ? kst(n.published) : t('time unknown')}</span></div>)}</details>}
  </>;
}

export default function JudgeSeen({ book, cycle, coin, us, onClose }: { book: string; cycle: string; coin: string; us: boolean; onClose: () => void }) {
  // a past cycle's data never changes — once received, it is not asked for again
  const q = useQuery({ queryKey: ['seen', book, cycle, coin], queryFn: () => getSeen(book, cycle, coin), staleTime: Infinity, refetchInterval: false, retry: false });
  return (
    <Modal title={`${coin} · ${cycleShort(cycle, us)} ${q.data?.shown === false ? t('data received in the cycle — not sent to the model') : t('data the model saw when deciding')}`} onClose={onClose}>
      <div className="jseen" role="region" aria-label={t('Data seen then')} tabIndex={0}>
        {q.data ? <Body d={q.data} us={us} /> : q.isError ? <Lost what={t('Data seen then')} why={(q.error as Error).message} /> : <div className="muted" role="status">{t('Loading…')}</div>}
      </div>
      <form method="dialog" style={{ textAlign: 'right' }}><button>{t('Close')}</button></form>
    </Modal>
  );
}
