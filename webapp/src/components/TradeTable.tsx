import type { Trade } from '../api';
import { pnlClass, usd, usdPct } from '../lib/format';
import { priceCell } from '../chart/model';
import { dayOnly, kst } from '../lib/time';
import { keys, reasonKo } from '../board/lib';
import { isOrder, sideText } from './chartModel';
import { t as tr } from '../i18n';


export default function TradeTable({ trades, selected, onSelect }:
  { trades: Trade[]; selected: number | null; onSelect: (i: number) => void }) {
  if (!trades.length) return <div className="panel muted">{tr('No trades')}</div>;
  // with an engine that has no per-trade P&L (stock rebalancing) or a trade of unknown P&L in the list, the total is '—' too — summing only the known ones gives a wrong total
  const sum = trades.reduce<number | null>((a, t) => (a == null || t.pnl_usd == null ? null : a + t.pnl_usd), 0);
  return (
    <div className="panel tscroll">
      <table>
        <thead><tr><th>{tr('Symbol')}</th><th>{tr('Side')}</th><th>{tr('Entry')}</th><th>{tr('Exit')}</th><th className="hide-sm">{tr('Entry price')}</th><th className="hide-sm">{tr('Exit price')}</th><th>{tr('P&L')}</th><th className="hide-sm">{tr('Reason')}</th></tr></thead>
        <tbody>
          {trades.map((t, i) => (
            <tr key={i} className={i === selected ? 'sel' : ''} {...keys(() => onSelect(i))}>
              <td>{t.symbol}</td>
              <td className={t.side === 'long' ? 'up' : t.side === 'short' ? 'down' : 'muted'}>
                {sideText(t)}</td>
              {isOrder(t) ? <td title={t.opened_at.slice(0, 10)}>{dayOnly(t.opened_at)}</td>      /* the order date is known only by day */
                : <td title={`${t.opened_at} (UTC)`}>{kst(t.opened_at)}</td>}
              {isOrder(t) ? <td className="muted" title={tr('A single order (rebalancing) — no matching exit record')}>—</td>
                : <td title={`${t.closed_at} (UTC)`}>{kst(t.closed_at)}</td>}
              <td className="hide-sm">{priceCell(t.entry_price)}</td><td className="hide-sm">{priceCell(t.exit_price)}</td>
              <td className={pnlClass(t.pnl_usd)}>{usdPct(t.pnl_usd, t.pnl_pct)}</td>
              <td className="muted hide-sm" title={t.reason ?? ''}>{reasonKo(t.reason)}</td>
            </tr>
          ))}
        </tbody>
        <tfoot><tr><td colSpan={4} className="muted">{tr('Total {n} trades', { n: trades.length })}</td><td className="hide-sm" /><td className="hide-sm" />
          <td className={pnlClass(sum)}>{usd(sum == null ? null : Math.round(sum * 100) / 100)}</td><td className="hide-sm" /></tr></tfoot>
      </table>
    </div>
  );
}
