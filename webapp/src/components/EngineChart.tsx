import { useEffect, useRef, type ReactNode } from 'react';
import { useQuery } from '@tanstack/react-query';
import {
  CandlestickSeries, createChart, createSeriesMarkers, LineStyle,
  TickMarkType, type IChartApi, type IPriceLine, type ISeriesApi, type ISeriesMarkersPluginApi, type Time, type UTCTimestamp,
} from 'lightweight-charts';
import { getCandles, type Candle, type Position, type Trade } from '../api';
import { tradeRange } from '../lib/selection';
import { dayOnly, kst } from '../lib/time';
import { fmtPrice } from '../lib/format';
import { srv, t as tr } from '../i18n';
import { buildMarkers, buildPriceLines, buildTradeLines, DOWN, initialRange, liveBar, liveFrom, pricePrecision, UP, type Ohlc, type PriceLine } from './chartModel';

const kstOf = (t: Time) => kst(new Date((t as number) * 1000).toISOString());

/** One bar chart. The chart and series are made once and only the data is setData'd — zoom range and selection survive the 10-second refresh.
 *  id = whose bars these are (fit the view again when it changes). live·tfSec = update the last bar with the current price (Board — so it moves between bar fetches). */
export function CandleChart({ id, symbol, candles, trades, positions, selected, live, tfSec, dateOnly, note, first }:
  { id: string; symbol: string; candles: Candle[]; trades: Trade[]; positions: Position[]; selected: Trade | null;
    live?: number | null; tfSec?: number; dateOnly?: boolean; note?: ReactNode; first?: number }) {      // first = bars in view at the start
  const noTime = useRef(dateOnly); noTime.current = dateOnly;      // stock daily bars have no time of day — the chart is made once, so the formatter reads the current value
  const box = useRef<HTMLDivElement>(null);
  const chart = useRef<IChartApi | null>(null);
  const series = useRef<ISeriesApi<'Candlestick'> | null>(null);
  const made = useRef<{ id: string; bar: Ohlc } | null>(null);      // last bar the screen made (to continue a new bar the server has not sent yet)
  const markers = useRef<ISeriesMarkersPluginApi<Time> | null>(null);
  const lines = useRef<IPriceLine[]>([]);
  const fitted = useRef<string>('');

  useEffect(() => {
    const c = createChart(box.current!, {
      autoSize: true,
      layout: { background: { color: '#131722' }, textColor: '#d1d4dc' },
      grid: { vertLines: { color: '#1e222d' }, horzLines: { color: '#1e222d' } },
      // keep tick labels short: date only on day-change ticks, time only otherwise (both would clip the left edge and overlap)
      timeScale: { timeVisible: true, tickMarkFormatter: (t: Time, type: TickMarkType) => (type < TickMarkType.Time ? kstOf(t).slice(0, 5) : kstOf(t).slice(6)) },
      localization: { timeFormatter: (t: Time) => (noTime.current ? dayOnly(new Date((t as number) * 1000).toISOString()) : `${kstOf(t)} KST`) },
    });
    series.current = c.addSeries(CandlestickSeries, {
      upColor: UP, downColor: DOWN, borderVisible: false, wickUpColor: UP, wickDownColor: DOWN,
    });
    markers.current = createSeriesMarkers(series.current, []);
    chart.current = c;
    return () => { c.remove(); chart.current = null; series.current = null; markers.current = null; lines.current = []; };
  }, []);

  // bar data — fit the view only when the symbol changes; keep the range on refresh
  useEffect(() => {
    const s = series.current;
    if (!s) return;
    const prec = pricePrecision(candles[candles.length - 1]?.c);
    s.applyOptions({ priceFormat: { type: 'custom', formatter: fmtPrice, minMove: +`1e-${prec}` } });
    s.setData(candles.map(k => ({ time: k.t as UTCTimestamp, open: k.o, high: k.h, low: k.l, close: k.c })));
    if (candles.length && fitted.current !== id) {
      fitted.current = id;
      const r = initialRange(candles.map(k => k.t), positions.filter(p => p.symbol === symbol), first);
      if (r) chart.current?.timeScale().setVisibleLogicalRange(r);
    }
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [candles, id, live == null]);      // when live drops (null) lay the received bars again — so an interim value placed on the last bar does not stay frozen (12-24 review round 3 N1)

  // current price → last bar (when bars are fetched again setData overwrites, and this effect re-applies right after)
  useEffect(() => {
    const s = series.current, last = candles[candles.length - 1];
    if (!s || !last || live == null || !tfSec) return;
    const b = liveBar(liveFrom(last, made.current, id), live, Date.now() / 1000, tfSec);
    made.current = { id, bar: b };
    s.update({ time: b.t as UTCTimestamp, open: b.o, high: b.h, low: b.l, close: b.c });
  }, [candles, live, tfSec, id]);

  // markers and price lines — re-applied when the data changes (the series stays)
  useEffect(() => {
    const s = series.current;
    if (!s) return;
    const bars = candles.map(k => k.t);
    const mine = trades.filter(t => t.symbol === symbol);
    const held = positions.filter(p => p.symbol === symbol);
    markers.current?.setMarkers(buildMarkers(mine, held, bars).map(m => ({ ...m, time: m.time as UTCTimestamp })));
    lines.current.forEach(l => s.removePriceLine(l));
    const want: PriceLine[] = [...buildPriceLines(held), ...(selected && selected.symbol === symbol ? buildTradeLines(selected) : [])];
    lines.current = want.map(l => s.createPriceLine({
      price: l.price, color: l.color, title: l.title, lineWidth: 1, axisLabelVisible: true,
      lineStyle: l.dashed ? LineStyle.Dashed : LineStyle.Solid,
    }));
  }, [candles, trades, positions, selected, symbol]);

  // trade selected → move to entry–exit ±20 bars (only when the selection changes)
  const selKey = selected ? `${selected.opened_at}|${selected.closed_at}|${selected.symbol}` : '';
  useEffect(() => {
    if (!selected || selected.symbol !== symbol || !candles.length) return;
    const r = tradeRange(selected, candles.map(k => k.t));
    if (r) chart.current?.timeScale().setVisibleLogicalRange(r);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [selKey, symbol, candles.length > 0]);

  return (
    <div className="panel" style={{ position: 'relative' }}>
      <div ref={box} className="chart" />
      {note && <div className="muted">{note}</div>}
    </div>
  );
}

/** The engine screen's chart — bars from the exchange and interval that engine watches. */
export default function EngineChart({ engine, symbol, trades, positions, selected }:
  { engine: string; symbol: string; trades: Trade[]; positions: Position[]; selected: Trade | null }) {
  const q = useQuery({ queryKey: ['candles', engine, symbol], queryFn: () => getCandles(engine, symbol) });
  const candles = q.data?.candles ?? [];
  return <CandleChart id={`${engine}|${symbol}`} symbol={symbol} candles={candles} trades={trades} positions={positions} selected={selected}
    dateOnly={q.data?.exchange === 'equity' && !/[mh]$/.test(q.data.tf)}
    note={q.isError || (q.errorUpdateCount > 0 && !q.data) ? tr('Could not load bars — retrying in 10 seconds') + (q.error ? ` (${srv(q.error.message)})` : '') : q.isSuccess && !candles.length ? tr('No bars for this symbol') : null} />;
}
