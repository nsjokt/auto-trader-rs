/* chart_tools.js — registry of the chart's drawing tools (M79 P5, 2026-12-17)
 *
 * One tool = one entry of TOOLS below. chart_view.js walks this table for everything the tools share: saving, restoring, deleting, choosing, editing, listing.
 * A new tool = (1) an entry in TOOLS (2) its button key in MODES (3) its button in DRAW_TOOLS of webapp/src/chart/model.ts. Nothing else.
 *
 * An entry:
 *   pts        clicks it takes (1, 2, 3)      preview  'line' (first point → cursor) | 'channel' (parallel channel) | null
 *   ask        'text' = asks for a text after the last click      legacy   a key of the old saved format (saved even when empty — the format stays as it was)
 *   from(pts, mode)  clicked points [{t,p}] → data      ser(d) → what is saved (data only)      load(v) → data (old formats too)
 *   build(d, G) → parts of the drawing [{kind:'pl'|'ser'|'prim', s, h}]   G = drawing functions given by chart_view (priceLine, line, ends, prim)
 *   hit(d, P, x, y) → distance on the screen (px) or null      P = {x(t), y(p)} screen position (null when it cannot be drawn)
 *   name(d, i) → text in the list      label  has a label box when edited      labelOf(d)  first text of the label box      restyle(d, parts)  what else follows an edit
 * Data holds time (t) and price (p) only, never screen positions — it stays in place when the zoom or the bar length changes.
 * Texts go through tr(english, slots) — the page gives its translation function (ChartView.create({tr})); without one they are English.
 * Browser = window.ChartTools, node (tests) = module.exports.
 */
(function (root, factory) {
  const m = factory();
  if (typeof module === 'object' && module.exports) module.exports = m; else root.ChartTools = m;
})(typeof self !== 'undefined' ? self : this, function () {
  const FIB = [0, 0.236, 0.382, 0.5, 0.618, 0.786, 1];
  const YELLOW = '#ffeb3b', BLUE = '#42a5f5', GREEN = '#26a69a', RED = '#ef5350';
  const API = { tr: (s, v) => s.replace(/\{(\w+)\}/g, (m, k) => (v && k in v ? String(v[k]) : m)) };
  const tr = (s, v) => API.tr(s, v);
  const NOAUTO = { priceLineVisible: false, lastValueVisible: false, crosshairMarkerVisible: false };

  function segDist(px, py, x1, y1, x2, y2) {
    const dx = x2 - x1, dy = y2 - y1, L2 = dx * dx + dy * dy;
    let t = L2 ? ((px - x1) * dx + (py - y1) * dy) / L2 : 0;
    t = Math.max(0, Math.min(1, t));
    return Math.hypot(px - (x1 + t * dx), py - (y1 + t * dy));
  }
  const nums = a => a.every(v => v != null && isFinite(v));
  // Price text of the legend, the names of drawn lines and the measure tool. Stock daily bars are float32 at the source, so 61.51 arrives as 61.5099983215332. Digits = the same rule as fmtPx of webapp chart/model (100 and up: 2 decimals, 1 and up: 4, below 1: 6 significant digits, which keeps very cheap coins readable)
  const pct = v => { const r = +v.toFixed(2) || 0; return (r > 0 ? '+' : r < 0 ? '−' : '') + Math.abs(r).toFixed(2) + '%'; };      // no sign when it rounds to 0 (−0.004 → 0.00%)
  const px = v => { const n = v == null ? NaN : +v, a = Math.abs(n); return isFinite(n) ? String(+(a >= 100 ? n.toFixed(2) : a >= 1 ? n.toFixed(4) : n.toPrecision(6))) : '–'; };
  function boxDist(x, y, xa, xb, ya, yb) {
    return Math.min(segDist(x, y, xa, ya, xb, ya), segDist(x, y, xa, yb, xb, yb), segDist(x, y, xa, ya, xa, yb), segDist(x, y, xb, ya, xb, yb));
  }
  const tnum = t => (typeof t === 'number' ? t : Math.floor(new Date(('' + t).length <= 10 ? t + 'T00:00:00Z' : t).getTime() / 1000));

  /** Numbers of the long/short position tool (risk/reward, target %, stop %). rr = null when the stop is on the target's side. */
  function posStats(d) {
    const long = d.target > d.entry;
    const tgt = (d.target / d.entry - 1) * 100, stp = (d.stop / d.entry - 1) * 100;
    const ok = long ? d.stop < d.entry : d.stop > d.entry;
    return { side: long ? 'long' : 'short', tgtPct: tgt, stopPct: stp, rr: ok && d.stop !== d.entry ? Math.abs(d.target - d.entry) / Math.abs(d.entry - d.stop) : null };
  }

  const TOOLS = {
    h: {
      pts: 1, legacy: true, label: true,
      from: ([a]) => ({ price: a.p }),
      ser: d => d.price,                                   // old format: a horizontal line nobody edited is one number
      load: v => ({ price: typeof v === 'object' ? v.price : v }),
      build: (d, G) => [G.priceLine({ price: d.price, color: YELLOW, lineWidth: 1, lineStyle: 0, axisLabelVisible: true, title: '' })],
      hit: (d, P, x, y) => { const Y = P.y(d.price); return Y == null ? null : Math.abs(y - Y); },
      name: d => `─ ${tr('Horizontal {price}', { price: px(d.price) })}`,
      restyle: (d, parts) => parts[0].h.applyOptions({ title: d.label || '' }),
    },
    t: {
      pts: 2, legacy: true, preview: 'line',
      from: ([a, b], m) => ({ t1: a.t, p1: a.p, t2: b.t, p2: b.p, kind: (m && m.kind) || 'trend' }),
      ser: d => ({ t1: d.t1, p1: d.p1, t2: d.t2, p2: d.p2, kind: d.kind }),
      load: v => ({ t1: v.t1, p1: v.p1, t2: v.t2, p2: v.p2, kind: v.kind || 'trend' }),
      build: (d, G) => [G.line(G.ends(d.t1, d.p1, d.t2, d.p2, d.kind), Object.assign({ color: YELLOW, lineWidth: 2 }, NOAUTO))],
      hit: (d, P, x, y) => { const a = [P.x(d.t1), P.y(d.p1), P.x(d.t2), P.y(d.p2)]; return nums(a) ? segDist(x, y, ...a) : null; },
      name: (d, i) => (d.kind === 'ray' ? `⟍ ${tr('Ray')}` : d.kind === 'extended' ? `⟷ ${tr('Extended line')}` : `╱ ${tr('Trend line')}`) + ` ${i + 1}`,
    },
    f: {
      pts: 2, legacy: true, preview: 'line',
      from: ([a, b]) => ({ p1: a.p, p2: b.p }),
      ser: d => ({ p1: d.p1, p2: d.p2 }),
      load: v => ({ p1: v.p1, p2: v.p2 }),
      build: (d, G) => FIB.map(L => G.priceLine({ price: d.p2 + (d.p1 - d.p2) * L, color: 'rgba(255,193,7,0.55)', lineWidth: 1, lineStyle: 2, axisLabelVisible: true, title: (L * 100).toFixed(1) + '%' })),
      hit: (d, P, x, y) => { let b = null; FIB.forEach(L => { const Y = P.y(d.p2 + (d.p1 - d.p2) * L); if (Y != null) b = Math.min(b == null ? Infinity : b, Math.abs(y - Y)); }); return b; },
      name: (d, i) => `⑆ ${tr('Fibonacci')} ${i + 1}`,
    },
    c: {
      pts: 3, legacy: true, preview: 'channel',
      from: ([a, b, c]) => ({ t1: a.t, p1: a.p, t2: b.t, p2: b.p, t3: c.t, p3: c.p }),
      ser: d => ({ t1: d.t1, p1: d.p1, t2: d.t2, p2: d.p2, t3: d.t3, p3: d.p3 }),
      load: v => ({ t1: v.t1, p1: v.p1, t2: v.t2, p2: v.p2, t3: v.t3, p3: v.p3 }),
      build: (d, G) => {
        const off = channelOffset(d), e = G.ends(d.t1, d.p1, d.t2, d.p2, G.unix ? 'extended' : 'trend');
        const o = Object.assign({ color: BLUE, lineWidth: 2 }, NOAUTO);
        return [G.line(e, o), G.line([[e[0][0], e[0][1] + off], [e[1][0], e[1][1] + off]], o)];
      },
      hit: (d, P, x, y) => {
        const off = channelOffset(d), a = [P.x(d.t1), P.y(d.p1), P.x(d.t2), P.y(d.p2)], b = [a[0], P.y(d.p1 + off), a[2], P.y(d.p2 + off)];
        return nums(a) && nums(b) ? Math.min(segDist(x, y, ...a), segDist(x, y, ...b)) : null;
      },
      name: (d, i) => `▱ ${tr('Parallel channel')} ${i + 1}`,
    },
    r: {
      pts: 2, legacy: true, preview: 'line',
      from: ([a, b]) => ({ t1: a.t, p1: a.p, t2: b.t, p2: b.p }),
      ser: d => ({ t1: d.t1, p1: d.p1, t2: d.t2, p2: d.p2 }),
      load: v => ({ t1: v.t1, p1: v.p1, t2: v.t2, p2: v.p2 }),
      build: (d, G) => [G.prim((d, P) => {
        const x1 = P.x(d.t1), x2 = P.x(d.t2), y1 = P.y(d.p1), y2 = P.y(d.p2); if (!nums([x1, x2, y1, y2])) return;
        const c = d.color || '#2962ff', ctx = P.ctx;
        ctx.fillStyle = c + '22'; ctx.fillRect(Math.min(x1, x2), Math.min(y1, y2), Math.abs(x2 - x1), Math.abs(y2 - y1));
        ctx.strokeStyle = c + 'd9'; ctx.lineWidth = Math.max(1, P.hr) * (d.w || 1); ctx.strokeRect(Math.min(x1, x2), Math.min(y1, y2), Math.abs(x2 - x1), Math.abs(y2 - y1));
      })],
      hit: (d, P, x, y) => { const a = [P.x(d.t1), P.x(d.t2), P.y(d.p1), P.y(d.p2)]; return nums(a) ? boxDist(x, y, Math.min(a[0], a[1]), Math.max(a[0], a[1]), Math.min(a[2], a[3]), Math.max(a[2], a[3])) : null; },
      name: (d, i) => `▭ ${tr('Box')} ${i + 1}`,
    },
    x: {
      pts: 1, legacy: true, ask: 'text', label: true, labelRequired: true,
      from: ([a], m) => ({ t: a.t, p: a.p, text: (m && m.text) || '' }),
      ser: d => ({ t: d.t, p: d.p, text: d.text }),
      load: v => ({ t: v.t, p: v.p, text: v.text }),
      build: (d, G) => [G.prim((d, P) => {
        const X = P.x(d.t), Y = P.y(d.p); if (X == null || Y == null) return;
        const ctx = P.ctx, fh = 10 + 2 * (d.w || 1);
        ctx.font = `${Math.round(fh * P.vr)}px -apple-system,sans-serif`;
        const w = ctx.measureText(d.text).width;
        ctx.fillStyle = 'rgba(19,23,34,0.75)'; ctx.fillRect(X - 4 * P.hr, Y - (fh + 2) * P.vr, w + 8 * P.hr, (fh + 6) * P.vr);
        ctx.fillStyle = d.color || YELLOW; ctx.fillText(d.text, X, Y);
      })],
      hit: (d, P, x, y) => { const X = P.x(d.t), Y = P.y(d.p); return X == null || Y == null ? null : Math.hypot(x - X, y - Y); },
      name: d => `T ${('' + (d.text || '')).slice(0, 10)}`,
      labelOf: d => d.text,
      restyle: d => { if (d.label) d.text = d.label; },
    },
    // ── added 12-17: vertical line · horizontal ray · long/short position ──
    v: {
      pts: 1,
      from: ([a]) => ({ t: a.t }),
      ser: d => ({ t: d.t }), load: v => ({ t: v.t }),
      build: (d, G) => [G.prim((d, P) => {
        const X = P.x(d.t); if (X == null) return;
        const ctx = P.ctx; ctx.strokeStyle = d.color || YELLOW; ctx.lineWidth = Math.max(1, P.hr) * (d.w || 1);
        ctx.beginPath(); ctx.moveTo(X, 0); ctx.lineTo(X, P.H); ctx.stroke();
      })],
      hit: (d, P, x) => { const X = P.x(d.t); return X == null ? null : Math.abs(x - X); },
      name: (d, i) => `│ ${tr('Vertical')} ${i + 1}`,
    },
    hr: {
      pts: 1, label: true,
      from: ([a]) => ({ t: a.t, p: a.p }),
      ser: d => ({ t: d.t, p: d.p }), load: v => ({ t: v.t, p: v.p }),
      build: (d, G) => [G.prim((d, P) => {
        const X = P.x(d.t), Y = P.y(d.p); if (X == null || Y == null) return;
        const ctx = P.ctx; ctx.strokeStyle = d.color || YELLOW; ctx.lineWidth = Math.max(1, P.hr) * (d.w || 1);
        ctx.beginPath(); ctx.moveTo(X, Y); ctx.lineTo(P.W, Y); ctx.stroke();
        if (d.label) { ctx.fillStyle = d.color || YELLOW; ctx.font = `${Math.round(11 * P.vr)}px -apple-system,sans-serif`; ctx.fillText(d.label, X + 4 * P.hr, Y - 4 * P.vr); }
      })],
      hit: (d, P, x, y) => { const X = P.x(d.t), Y = P.y(d.p); if (X == null || Y == null) return null; return x >= X ? Math.abs(y - Y) : Math.hypot(x - X, y - Y); },
      name: d => `→ ${tr('Horizontal ray {price}', { price: px(d.p) })}`,
    },
    pos: {
      pts: 3, preview: 'line',
      // clicks = entry → stop → target (the box ends at the time of the target click). Target above the entry = long, below = short.
      from: ([a, b, c]) => ({ t1: a.t, entry: a.p, stop: b.p, t2: tnum(c.t) > tnum(a.t) ? c.t : (tnum(b.t) > tnum(a.t) ? b.t : c.t), target: c.p }),
      ser: d => ({ t1: d.t1, t2: d.t2, entry: d.entry, stop: d.stop, target: d.target }),
      load: v => ({ t1: v.t1, t2: v.t2, entry: v.entry, stop: v.stop, target: v.target }),
      build: (d, G) => [G.prim((d, P) => {
        let x1 = P.x(d.t1), x2 = P.x(d.t2); const ye = P.y(d.entry), ys = P.y(d.stop), yt = P.y(d.target);
        if (!nums([x1, ye, ys, yt])) return;
        if (x2 == null || x2 <= x1) x2 = x1 + 120 * P.hr;
        const ctx = P.ctx, W = x2 - x1;
        ctx.fillStyle = 'rgba(38,166,154,0.22)'; ctx.fillRect(x1, Math.min(ye, yt), W, Math.abs(yt - ye));
        ctx.fillStyle = 'rgba(239,83,80,0.22)'; ctx.fillRect(x1, Math.min(ye, ys), W, Math.abs(ys - ye));
        ctx.strokeStyle = '#d1d4dc'; ctx.lineWidth = Math.max(1, P.hr); ctx.beginPath(); ctx.moveTo(x1, ye); ctx.lineTo(x2, ye); ctx.stroke();
        const s = posStats(d), f = pct;
        ctx.font = `${Math.round(11 * P.vr)}px -apple-system,sans-serif`;
        ctx.fillStyle = GREEN; ctx.fillText(tr('Target {pct}', { pct: f(s.tgtPct) }), x1 + 4 * P.hr, yt + (yt < ye ? 13 : -4) * P.vr);
        ctx.fillStyle = RED; ctx.fillText(tr('Stop {pct}', { pct: f(s.stopPct) }), x1 + 4 * P.hr, ys + (ys < ye ? 13 : -4) * P.vr);
        ctx.fillStyle = '#d1d4dc'; ctx.fillText(`${s.side === 'long' ? tr('Long, risk/reward') : tr('Short, risk/reward')} ${s.rr == null ? `— (${tr('stop on the wrong side')})` : s.rr.toFixed(2)}`, x1 + 4 * P.hr, ye - 4 * P.vr);
      })],
      hit: (d, P, x, y) => {
        const x1 = P.x(d.t1); let x2 = P.x(d.t2); const ys = [P.y(d.entry), P.y(d.stop), P.y(d.target)];
        if (!nums([x1, ...ys])) return null;
        if (x2 == null || x2 <= x1) x2 = x1 + 120;
        const ya = Math.min(...ys), yb = Math.max(...ys);
        return x >= x1 && x <= x2 && y >= ya && y <= yb ? 0 : boxDist(x, y, x1, x2, ya, yb);
      },
      name: d => { const s = posStats(d); return `${s.side === 'long' ? `▲ ${tr('Long position, risk/reward')}` : `▼ ${tr('Short position, risk/reward')}`} ${s.rr == null ? '—' : s.rr.toFixed(2)}`; },
    },
  };

  function channelOffset(d) {
    const a = tnum(d.t1), b = tnum(d.t2), slope = b !== a ? (d.p2 - d.p1) / (b - a) : 0;
    return d.p3 - (d.p1 + slope * (tnum(d.t3) - a));
  }

  // button key → (tool, options). Several buttons can use one tool (trend line, ray, extended line = 't').
  const MODES = {
    h: { tool: 'h' }, hr: { tool: 'hr' }, v: { tool: 'v' }, t: { tool: 't' }, ray: { tool: 't', kind: 'ray' }, ext: { tool: 't', kind: 'extended' },
    c: { tool: 'c' }, f: { tool: 'f' }, r: { tool: 'r' }, x: { tool: 'x' }, pos: { tool: 'pos' },
  };

  const STYLE_KEYS = ['color', 'w', 'label'];
  const styleOf = d => { const o = {}; STYLE_KEYS.forEach(k => { if (d[k]) o[k] = d[k]; }); return o; };
  const empty = () => { const o = {}; Object.keys(TOOLS).forEach(k => { o[k] = []; }); return o; };

  /** What is saved (the old format: old keys always, even empty; new keys only with a drawing). A style is there only after an edit. */
  function serialize(drawings) {
    const out = {};
    Object.keys(TOOLS).forEach(k => {
      const T = TOOLS[k], arr = drawings[k] || [];
      if (!T.legacy && !arr.length) return;
      out[k] = arr.map(d => {
        const v = T.ser(d), st = styleOf(d);
        if (!Object.keys(st).length) return v;
        return typeof v === 'object' ? Object.assign(v, st) : Object.assign({ price: v }, st);
      });
    });
    return out;
  }
  /** Saved value → [{key, data, style}] (restored in the order of the registry, unknown keys skipped). */
  function restoreList(s) {
    const out = [];
    if (!s) return out;
    Object.keys(TOOLS).forEach(k => (s[k] || []).forEach(src => {
      if (tag(k, src) == null) return;      // one unreadable entry must not keep the others from coming back
      out.push({ key: k, data: TOOLS[k].load(src), style: styleOf(src) });
    }));
    return out;
  }
  const hasAny = s => !!s && Object.keys(TOOLS).some(k => !!s[k]);     // old rule: a key that is there, even an empty list, means the server's copy is used

  // Tag of one drawing = tool key + its saved text (old shapes are brought to the present one before comparing). Unknown tool or unreadable entry = null
  const tag = (k, v) => { try { return k + '|' + JSON.stringify(serialize({ [k]: [Object.assign(TOOLS[k].load(v), styleOf(v))] })[k][0]); } catch (e) { return null; } };
  const tags = s => { const o = new Set(); Object.keys(s || {}).forEach(k => [].concat(s[k]).forEach(v => o.add(tag(k, v)))); o.delete(null); return o; };
  /** Changes that made list a into b = {tag: true (added) | false (removed)}. A changed colour = the old one removed, the new one added. */
  const diff = (a, b) => { const x = tags(a), y = tags(b), o = {}; x.forEach(t => { if (!y.has(t)) o[t] = false; }); y.forEach(t => { if (!x.has(t)) o[t] = true; }); return o; };
  /** Puts the changes ops onto the saved copy s (all = clears everything first). What ops does not mention stays: drawings of another window, unknown tools, unreadable entries. */
  const apply = (s, ops, all) => {
    const out = serialize({}), had = all ? new Set() : tags(s);
    if (!all) Object.keys(s || {}).forEach(k => { const left = [].concat(s[k]).filter(v => ops[tag(k, v)] !== false); if (left.length) out[k] = left; });
    Object.keys(ops).forEach(t => { if (!ops[t] || had.has(t)) return; const i = t.indexOf('|'), k = t.slice(0, i); (out[k] = out[k] || []).push(JSON.parse(t.slice(i + 1))); });
    return out;
  };

  return Object.assign(API, { TOOLS, MODES, FIB, serialize, restoreList, hasAny, diff, apply, empty, styleOf, posStats, segDist, channelOffset, px, pct });
});
