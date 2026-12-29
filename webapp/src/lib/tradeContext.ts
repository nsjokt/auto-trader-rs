// Trade context (12-10) display — the context of /api/v2/trade_context as [name, value] rows per group.
import { msg, t } from '../i18n';
import { reasonKo } from '../board/lib';
import { minus } from './format';

type C = Record<string, unknown>;
const n = (v: unknown) => (typeof v === 'number' && isFinite(v) ? v : null);
const pct = (v: number) => minus(`${+v.toFixed(2) > 0 ? '+' : ''}${+v.toFixed(2)}%`);
const usd = (v: number) => `${+v.toFixed(2) < 0 ? '−' : ''}$${Math.abs(v).toFixed(2)}`;
const abs = (v: number) => `${+v.toFixed(2)}%`;   // value without direction (volatility)
const fix = (d: number) => (v: number) => minus(String(+v.toFixed(d)));
const DAY = [msg('Mon'), msg('Tue'), msg('Wed'), msg('Thu'), msg('Fri'), msg('Sat'), msg('Sun')];

const SPEC: [string, [string, string, (v: number) => string][]][] = [
  [msg('Market at entry'), [
    ['vs_sma20_pct', msg('vs 20-day MA'), pct], ['vs_sma50_pct', msg('vs 50-day MA'), pct], ['vs_sma200_pct', msg('vs 200-day MA'), pct],
    ['ret7_pct', msg('7-day return'), pct], ['ret30_pct', msg('30-day return'), pct], ['atr14_pct', 'ATR(14)', abs], ['rvol30_ann_pct', msg('30-day volatility (annual)'), abs],
    ['rsi14', 'RSI(14)', fix(1)], ['vol_z20', msg('Volume z (20-day)'), fix(2)],
    ['from_high20_pct', msg('vs 20-day high'), pct], ['from_low20_pct', msg('vs 20-day low'), pct],
    ['btc_vs_sma200_pct', msg('BTC vs 200-day MA'), pct], ['btc_ret30_pct', msg('BTC 30-day return'), pct]]],
  [msg('Path while holding'), [
    ['mfe_pct', msg('Max gain (MFE)'), pct], ['mae_pct', msg('Max loss (MAE)'), pct], ['realized_pct', msg('Realised (price)'), pct],
    ['giveback_pct', msg('Given back from max gain'), v => minus(`${+v.toFixed(2)}%p`)],
    ['hold_hours', msg('Holding time'), v => (v >= 48 ? t('{d} days', { d: +(v / 24).toFixed(1) }) : t('{h} hours', { h: +v.toFixed(1) }))]]],
  [msg('Exit'), [
    ['exit_vs_sma20_pct', msg('vs 20-day MA at exit'), pct], ['exit_rsi14', msg('RSI(14) at exit'), fix(1)], ['exit_ret7_pct', msg('7-day return at exit'), pct]]],
  [msg('Costs'), [['gross_usd', msg('Price P&L'), usd], ['funding_usd', msg('Funding'), usd], ['fee_usd', msg('Fee'), usd]]],
];

export function ctxGroups(c: C): { title: string; rows: [string, string][] }[] {
  const out = SPEC.map(([title, items]) => ({
    title: t(title), rows: items.flatMap(([k, label, f]) => { const v = n(c[k]); return v == null ? [] : [[t(label), f(v)] as [string, string]]; }),
  }));
  const wd = n(c.weekday), hr = n(c.hour_utc);
  if (wd != null && hr != null) {           // UTC → KST (+9), past midnight → next weekday
    const h = hr + 9;
    out[0].rows.push([t('Entry weekday and hour'), t('{day} {h}h KST', { day: t(DAY[(wd + (h >= 24 ? 1 : 0)) % 7]), h: h % 24 })]);
  }
  if (c.path_complete === false) out[1].rows.push([t('Path'), t('No data up to the exit')]);
  if (typeof c.exit_reason === 'string' && c.exit_reason) out[2].rows.unshift([t('Exit reason'), reasonKo(c.exit_reason)]);
  return out.filter(g => g.rows.length);
}
