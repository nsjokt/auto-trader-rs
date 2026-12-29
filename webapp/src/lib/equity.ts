/** Equity curve SVG path (missing value = gap, restart with 'M'). Pure function. */
export function sparkPath(vals: (number | null)[], w: number, h: number): string {
  const xs = vals.filter((v): v is number => v != null);
  if (xs.length < 2) return '';
  const lo = Math.min(...xs), hi = Math.max(...xs), span = hi - lo || 1;
  const dx = vals.length > 1 ? w / (vals.length - 1) : 0;
  let out = '', pen = false;
  vals.forEach((v, i) => {
    if (v == null) { pen = false; return; }
    const y = h - ((v - lo) / span) * h;
    out += `${pen ? 'L' : 'M'}${(i * dx).toFixed(1)},${y.toFixed(1)}`;
    pen = true;
  });
  return out;
}
