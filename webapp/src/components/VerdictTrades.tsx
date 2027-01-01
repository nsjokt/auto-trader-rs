// The trades a verdict counted, on the bars the rule was tested on. A backtest: nothing here was bought.
import { useMemo, useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { getVerdictTrades, type Drawn, type Trade } from '../api';
import { t } from '../i18n';
import { pnlClass, signed } from '../lib/format';
import { CandleChart } from './EngineChart';

const NONE: never[] = [];
const iso = (s: number) => new Date(s * 1000).toISOString();
export const asTrade = (symbol: string, x: Drawn['trades'][number]): Trade => ({
  symbol, side: x.side > 0 ? 'long' : 'short', opened_at: iso(x.opened), closed_at: iso(x.closed), entry_price: x.entry, exit_price: x.exit, pnl_pct: x.pct, pnl_usd: null, size_usd: null, reason: x.reason });

export default function VerdictTrades({ file, tf }: { file: string; tf: string }) {
  const q = useQuery({ queryKey: ['verdict trades', file], queryFn: () => getVerdictTrades(file), refetchInterval: false });
  const [on, setOn] = useState(0), [pick, setPick] = useState<number | null>(null);
  const d = q.data?.[on];
  const all = useMemo(() => d?.trades.map(x => asTrade(d.symbol, x)) ?? [], [d]), bars = useMemo(() => d?.bars.map(([t, o, h, l, c]) => ({ t, o, h, l, c, v: 0 })) ?? [], [d]);      // the chart lays its bars again when these change
  if (q.isError) return <div className="down">{t('Could not read the trades — {why}', { why: (q.error as Error).message })}</div>;
  if (!q.data) return <div className="muted">{t('Loading…')}</div>;
  if (!d?.bars.length) return <div className="down">{t('Could not read the trades — {why}', { why: t('No bars for this symbol') })}</div>;
  const won = d.trades.filter(x => x.pct > 0).length, before = d.trades.filter(x => x.opened < d.bars[0][0]).length;
  const day = (s: string) => (/[dw]$/.test(tf) ? s.slice(0, 10) : s.slice(0, 16).replace('T', ' '));
  return (
    <div className="vtrades">
      <div>
        {q.data.length > 1 && <div>{q.data.map((x, i) => <button key={x.symbol} className={i === on ? 'on' : ''} aria-pressed={i === on} onClick={() => { setOn(i); setPick(null); }} translate="no">{x.symbol}</button>)}</div>}
        <div className="stats"><div><span>{t('Trades')}</span>{all.length}</div><div><span>{t('Won')}</span>{won}</div><div><span>{t('Win rate')}</span>{all.length ? `${Math.round(won / all.length * 100)}%` : '—'}</div></div>
        <div className="muted">{t('Backtest, after costs. Times are UTC. Pick a trade to see it on the chart.')}{before > 0 && ` ${t('{n} trades are older than the chart.', { n: before })}`}</div>
        <div className="vrows">{all.map((x, i) => (
          <button key={i} className={i === pick ? 'on' : ''} aria-pressed={i === pick} disabled={d.trades[i].opened < d.bars[0][0]} onClick={() => setPick(i)}>
            <span className={x.side === 'long' ? 'up' : 'down'}>{t(x.side)}</span><span>{day(x.opened_at)} → {day(x.closed_at)}</span><b className={pnlClass(x.pnl_pct, 1)}>{signed(d.trades[i].pct, 1)}%</b></button>)).reverse()}</div>
      </div>
      <CandleChart id={`${file}|${d.symbol}`} symbol={d.symbol} candles={bars} trades={all} positions={NONE} selected={pick == null ? null : all[pick]} dateOnly={/[dw]$/.test(tf)} first={365} />
    </div>);
}
