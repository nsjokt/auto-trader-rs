import { t } from '../i18n';

// API times = UTC ISO ('Z'). Screen = KST (UTC+9, no daylight saving → fixed offset).
export const toSec = (iso: string): number => Math.floor(Date.parse(iso) / 1000);

const pad = (n: number) => String(n).padStart(2, '0');

/** MM/DD of a date-only value (stock order date — the server appends 'T00:00:00'). kst() would add a '09:00' that was never there (12-25 review round 4 C-06) */
export const dayOnly = (iso: string): string => iso.slice(5, 10).replace('-', '/');

export function kst(iso: string): string {
  const d = new Date(Date.parse(iso) + 9 * 3600 * 1000);
  return `${pad(d.getUTCMonth() + 1)}/${pad(d.getUTCDate())} ${pad(d.getUTCHours())}:${pad(d.getUTCMinutes())}`;
}

/** With the year (tables and records spanning years). A value without a time zone is read as UTC — passed as is, the browser reads it as local time and is 9 hours off. */
export function kstFull(iso: string): string {
  const t = Date.parse(/(Z|[+-]\d\d:?\d\d)$/i.test(iso) ? iso : `${iso}Z`);
  return Number.isFinite(t) ? new Date(t + 9 * 3600 * 1000).toISOString().slice(0, 16).replace('T', ' ') : iso;
}

/** Holding time (start, now = seconds) — the one calculation shared by the engine screen (holdText) and the chart screen (chart/model holdTxt).
 *  dateOnly = entry known only by date (stocks): no hour units — writing '27 hours' without knowing the time claims precision we lack (12-25 batch 2 review N-4) */
export function holdFrom(startSec: number, nowSec: number, dateOnly = false): string {
  const h = Math.max(0, Math.floor((nowSec - startSec) / 3600));
  if (dateOnly) return h < 24 ? t('same day') : t('day {d}', { d: Math.floor(h / 24) });
  return h < 48 ? t('{h} h', { h }) : t('day {d}', { d: Math.floor(h / 24) });
}
export const holdText = (iso: string, nowSec: number, dateOnly = false): string => holdFrom(toSec(iso), nowSec, dateOnly);

/** Time of the last bar at or before sec (bars = ascending start times). Earlier than the first bar → the first bar. */
export function barTime(sec: number, bars: number[]): number {
  let lo = 0, hi = bars.length - 1, ans = bars[0];
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    if (bars[mid] <= sec) { ans = bars[mid]; lo = mid + 1; } else hi = mid - 1;
  }
  return ans;
}
