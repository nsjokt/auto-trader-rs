import { t } from '../i18n';

const MINUS = '−';

/** Negative sign → the screen's one (−). */
export const minus = (s: string) => s.replace('-', MINUS);

/** Sign from the rounded value — from the raw value −0.004 becomes '−0.00'. */
export const signed = (v: number, digits: number, prefix = '') => {
  const r = +v.toFixed(digits);
  return (r > 0 ? '+' : r < 0 ? MINUS : '') + prefix + Math.abs(v).toFixed(digits);
};

export const usd = (v: number | null | undefined): string => (v == null ? '—' : signed(v, 2, '$'));

export function pnlText(pct: number | null, usdV: number | null): string {
  if (pct == null && usdV == null) return '—';
  const v = +(pct ?? usdV ?? 0).toFixed(2);
  const word = v > 0 ? t('gain') : v < 0 ? t('loss') : t('unchanged');
  const parts = [pct != null ? signed(pct, 2) + '%' : null, usdV != null ? `(${usd(usdV)})` : null];
  return `${word} ${parts.filter(Boolean).join(' ')}`;
}

/** Colour also from the sign of the shown number (digits decimals) — from the raw value 'flat 0.00%' turns red. */
export const pnlClass = (v: number | null | undefined, digits = 2): 'up' | 'down' | 'flat' => {
  const r = +(v ?? 0).toFixed(digits);
  return r > 0 ? 'up' : r < 0 ? 'down' : 'flat';
};

/** Amount + % in brackets — `+$9.68 (+7.80%)`. No % → amount only, no amount → '—'. */
export function usdPct(v: number | null | undefined, pct: number | null | undefined): string {
  if (v == null) return '—';
  return pct == null ? usd(v) : `${usd(v)} (${signed(pct, 2)}%)`;
}

/** Price scale — below 1: 4 significant digits, else 2 decimals, trailing zeros removed (so the scale width does not eat the chart). */
export function fmtPrice(p: number): string {
  const s = Math.abs(p) < 1 ? p.toPrecision(4) : p.toFixed(2);
  return s.includes('.') ? s.replace(/0+$/, '').replace(/\.$/, '') : s;
}
