import type { Position } from '../api';
import { pnlClass, pnlText } from '../lib/format';
import { priceCell, stopText } from '../chart/model';
import { dayOnly, holdText, kst } from '../lib/time';
import { ko, press } from '../board/lib';
import Lost from './Lost';
import Term from './Term';
import { t } from '../i18n';

const num = (v: number | null) => (v == null ? '—' : v.toLocaleString(undefined, { maximumSignificantDigits: 6 }));

export default function PositionCards({ positions, hedge, dateOnly, onPick }:      // dateOnly = stock engine (entry known only by date — the server appends 'T00:00:00Z')
  { positions: Position[]; hedge: boolean; dateOnly?: boolean; onPick: (symbol: string) => void }) {
  if (!positions.length) return <div className="panel muted">{t('No open positions')}</div>;
  const now = Date.now() / 1000;
  return (
    <div className="cards">
      {positions.map(p => (
        <div key={p.position_id} className="panel card" {...press(() => onPick(p.symbol))} style={{ cursor: 'pointer' }}>
          <div><b>{p.symbol}</b> <span className={p.side === 'long' ? 'up' : p.side === 'short' ? 'down' : 'muted'}>
            {ko(p.side)}</span>
            <span className="muted"> · ${num(p.size_usd)}</span></div>
          <div className="muted" title={p.opened_at ? (dateOnly ? p.opened_at.slice(0, 10) : `${p.opened_at} (UTC)`) : ''}>
            {t('Entry')} {p.opened_at ? `${dateOnly ? dayOnly(p.opened_at) : kst(p.opened_at)} · ${holdText(p.opened_at, now, dateOnly)}` : '—'}</div>
          <div>{t('Entry price')} {priceCell(p.entry_price)} → {t('now')} {priceCell(p.last_price)}</div>
          <Lost what={t('Part of the holding record')} why={p.error} />{!hedge && <Lost what={t('Current value')} why={p.price_error} />}
          <div className={pnlClass(p.unrealized_pct)}>
            {hedge ? <Term k="hedge">{t('Hedge position — no price P&L')}</Term> : pnlText(p.unrealized_pct, p.unrealized_usd)}</div>
          {(p.sl_price != null || p.tp_price != null) &&
            <div className="muted">{t('Stop')} {priceCell(p.sl_price)} · {t('Target')} {priceCell(p.tp_price)}</div>}
          {!hedge && stopText(p, p.sl_price, p.last_price) && <div className="muted" title={t('Excludes fees and funding')}>{t('To stop')} {stopText(p, p.sl_price, p.last_price)}</div>}
        </div>
      ))}
    </div>
  );
}
