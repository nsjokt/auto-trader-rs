// LLM decision engine visualisation (user 12-11 'graphs and tables rather than text'): total virtual P&L · decision map · symbol cards (daily bars the LLM saw + entry/exit).
import { msg, t } from '../i18n';
import { useEffect, useRef, useState } from 'react';
import {
  AreaSeries, CandlestickSeries, createChart, createSeriesMarkers, LineStyle, type Time, type UTCTimestamp,
} from 'lightweight-charts';
import type { JudgeCard, JudgeViz as Viz } from '../api';
import { cellLook, cycleShort, equityPoints, nextCell, secLabel } from '../lib/judge';
import { BASE, CANDLES, DOWN, UP } from './chartModel';
import JudgeSeen from './JudgeSeen';
import { ko, reasonKo } from '../board/lib';
import { pnlClass, signed, usd } from '../lib/format';

const SIDE: Record<string, string> = { long: msg('long'), short: msg('short') };
const STATUS: Record<string, string> = { open: msg('Open'), pending: msg('Entry pending'), exit: msg('Exit') };
const pctTxt = (v: number | null | undefined) => (v == null ? '' : `${signed(v, 2)}%`);

function EquityChart({ eq, us }: { eq: Viz['equity']; us: boolean }) {
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const pts = equityPoints(eq);
    if (!box.current || !pts.length) return;
    const fmt = (t: Time) => secLabel(t as number, us);
    const c = createChart(box.current, { ...BASE, timeScale: { ...BASE.timeScale, tickMarkFormatter: fmt }, localization: { timeFormatter: fmt } });
    const last = pts[pts.length - 1].value;
    const col = last >= 0 ? UP : DOWN;
    c.addSeries(AreaSeries, { lineColor: col, topColor: last >= 0 ? 'rgba(38,166,154,0.3)' : 'rgba(239,83,80,0.3)', bottomColor: 'rgba(0,0,0,0)', lineWidth: 2 })
      .setData(pts.map(p => ({ time: p.time as UTCTimestamp, value: p.value })));
    c.timeScale().fitContent();
    return () => c.remove();
  }, [eq, us]);
  const last = eq[eq.length - 1];
  return (
    <div className="panel"><b>{t('Total virtual P&L')}</b> <span className="muted">· {t('realised + unrealised, one point per cycle')}
      {last ? ` · ${t('now {total} (realised {realised})', { total: usd(last.total), realised: usd(last.realized) })}` : ''}{eq.some(p => p.total == null) ? ` · ${t('cycles with an unknown value get no point')}` : ''}</span>
      {eq.length ? <div ref={box} className="jeq" /> : <div className="muted">{t('No valuation records')}</div>}
    </div>
  );
}

function DecisionMap({ m, us, book }: { m: Viz['map']; us: boolean; book: string }) {
  const [at, setAt] = useState<{ cycle: string; coin: string } | null>(null);
  const box = useRef<HTMLDivElement>(null), newest = m.cycles[m.cycles.length - 1];
  useEffect(() => { if (box.current) box.current.scrollLeft = box.current.scrollWidth; }, [newest]);   // newest cycle is at the right end — show it from the start (and scroll back to the end when a new cycle arrives)
  if (!m.cycles.length) return null;
  return (
    <div className="panel"><b>{t('Decision map')}</b> <span className="muted">· {t('colour = side (green long, red short), strength = confidence 1–3, ● entry · ✕ exit, empty cell = failure · click a cell for the data the model saw then (arrow keys move)')}</span>
      <div className="tscroll" ref={box}><table className="jmap" onKeyDown={e => {
        const to = nextCell((e.target as HTMLElement).closest('td'), e.key)?.querySelector('button');
        if (to) { e.preventDefault(); to.focus(); }
      }}><thead><tr><th />
        {m.cycles.map(c => <th key={c}>{cycleShort(c, us)}</th>)}</tr></thead><tbody>
        {m.coins.map(coin => (
          <tr key={coin}><td><b>{coin}</b></td>
            {m.cycles.map(c => {
              const x = m.cells[coin]?.[c], k = cellLook(x), mk = m.marks[coin]?.[c];
              const what = `${coin} ${cycleShort(c, us)} · ${x ? `${t(SIDE[x.d] ?? 'idle')} · ${t('confidence {c}', { c: x.c ?? '—' })}` : t('no decision')}${mk === 'entry' ? ` · ${t('entry')}` : mk === 'exit' ? ` · ${t('exit')}` : ''}`;
              // hundreds of cells, so Tab stops only on the newest cycle
              return <td key={c} style={{ background: k.bg }}><button title={what} aria-label={`${what} — ${t('data seen then')}`} aria-haspopup="dialog" tabIndex={c === newest ? 0 : -1} onClick={() => setAt({ cycle: c, coin })}>
                {k.txt}{mk === 'entry' ? '●' : mk === 'exit' ? '✕' : ''}</button></td>;
            })}</tr>))}
      </tbody></table></div>
      {at && <JudgeSeen book={book} {...at} us={us} onClose={() => setAt(null)} />}
    </div>
  );
}

function MiniChart({ card }: { card: JudgeCard }) {
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!box.current || !card.bars.length) return;
    const c = createChart(box.current, { ...BASE, timeScale: { ...BASE.timeScale, visible: false } });
    const s = c.addSeries(CandlestickSeries, CANDLES);
    s.setData(card.bars.map(b => ({ time: b[0] as UTCTimestamp, open: b[1], high: b[2], low: b[3], close: b[4] })));
    const first = card.bars[0][0], lastT = card.bars[card.bars.length - 1][0];
    const snap = (t: number) => card.bars.reduce((best, b) => (b[0] <= t ? b[0] : best), first);   // snap to bar time
    const long = card.side === 'long';
    const mk = [];
    if (card.entry && card.entry.t >= first && card.entry.t <= lastT + 86400)
      mk.push({ time: snap(card.entry.t) as Time, position: long ? 'belowBar' : 'aboveBar', color: '#58a6ff', shape: long ? 'arrowUp' : 'arrowDown', text: '' } as const);      // the label is on the right price line ('Entry') — writing it here too overlaps the exit reason a bar or two later
    if (card.exit && card.exit.t >= first && card.exit.t <= lastT + 86400)
      mk.push({ time: snap(card.exit.t) as Time, position: 'aboveBar', color: '#f0b90b', shape: 'circle', text: card.exit.reason ? reasonKo(card.exit.reason) : t('Exit') } as const);
    createSeriesMarkers(s, mk);
    if (card.entry) s.createPriceLine({ price: card.entry.px, color: '#58a6ff', lineWidth: 1, lineStyle: LineStyle.Dashed, axisLabelVisible: true, title: t('Entry') });
    if (card.exit) s.createPriceLine({ price: card.exit.px, color: '#f0b90b', lineWidth: 1, lineStyle: LineStyle.Dashed, axisLabelVisible: true, title: t('Exit') });
    c.timeScale().fitContent();
    return () => c.remove();
  }, [card]);
  return card.bars.length ? <div ref={box} className="jmini" /> : <div className="muted jmini">{t('No quotes (outside the last snapshot)')}</div>;
}

function Card({ card }: { card: JudgeCard }) {
  return (
    <div className="jcard">
      <div><b>{card.coin}</b> <b className={card.side === 'long' ? 'up' : 'down'}>{SIDE[card.side] != null ? t(SIDE[card.side]) : undefined}</b>{' '}
        <span className="muted">{STATUS[card.status] != null ? t(STATUS[card.status]) : undefined}{card.status === 'pending' && card.for ? ` · ${t('{day} open', { day: card.for })}` : ''}{card.next ? ` · ${t('next decision {at}', { at: card.next })}` : ''} · {ko(card.mode)} · {t('confidence {c}', { c: card.confidence ?? '—' })}</span>
        {card.pct != null ? <b className={pnlClass(card.pct)} style={{ float: 'right' }}>{pctTxt(card.pct)}</b> : null}
      </div>
      <MiniChart card={card} />
      {card.reason ? <details><summary className="muted">{t('Show reason')}</summary><div className="jwhy" translate="no">{card.reason}</div></details> : null}
    </div>
  );
}

export default function JudgeViz({ v, us, book }: { v: Viz; us: boolean; book: string }) {
  return (
    <>
      <EquityChart eq={v.equity} us={us} />
      <DecisionMap m={v.map} us={us} book={book} />
      <div className="panel"><b>{t('Symbol cards')}</b> <span className="muted">· {t('open · entry pending · recent exits — chart = the {bars} the LLM saw when deciding (joined cycle by cycle) · open = from before entry to now · exit = around that trade', { bars: v.bar_tf === '4h' ? t('4-hour bars') : t('daily bars') })}</span>
        {v.cards.length ? <div className="jcards">{v.cards.map((c, i) => <Card key={`${c.coin}-${c.status}-${i}`} card={c} />)}</div>
          : <div className="muted">{t('none')}</div>}
      </div>
    </>
  );
}
