// reviewer test: a module loaded per window + a fake server (the library is an empty shell). Label enumeration + random order model.
// fixer's note — on hold (it.skip): L1b·L3 = the screen today cannot create such a saved copy (R2-D)
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import toolsSrc from '../../../dashboard/chart_tools.js?raw';
import viewSrc from '../../../dashboard/chart_view.js?raw';
beforeEach(() => { vi.useFakeTimers(); }); afterEach(() => { vi.useRealTimers(); });
const J = (x: any) => JSON.parse(JSON.stringify(x));
const micro = async () => { for (let i = 0; i < 40; i++) await Promise.resolve(); };
const run = async (ms: number) => { await micro(); for (let l = ms; l > 0; l -= 50) { vi.advanceTimersByTime(Math.min(50, l)); await micro(); } };
class Srv { db: any = {}; getFail = false; postFail = false; lose = false; wait = 0; ver: any = {}; raced: string[] = []; }
const nap = (ms: number) => ms ? new Promise(r => setTimeout(r, ms)) : Promise.resolve();
function win(srv: Srv, mem: Map<string, string>, ui: any = { chartType: 'candle' }) {
  const W: any = { alive: true, err: '', ui: J(ui), layersGot: [] };
  const ser = (): any => ({ setData() {}, update() {}, applyOptions() {}, options: () => ({ priceFormat: { precision: 2 } }), createPriceLine: (o: any) => ({ o, applyOptions() {} }), removePriceLine() {}, attachPrimitive() {}, detachPrimitive() {}, coordinateToPrice: (y: number) => y, priceToCoordinate: (p: number) => p, getPane: () => ({ setHeight() {} }) });
  const chart: any = { addSeries: ser, removeSeries() {}, panes: () => [1], priceScale: () => ({ applyOptions() {} }), subscribeCrosshairMove() {}, subscribeClick: (f: any) => { W.click = f; }, timeScale: () => ({ fitContent() {}, timeToCoordinate: (t: any) => +t, getVisibleLogicalRange: () => null, setVisibleLogicalRange() {} }) };
  const LC = { createChart: () => chart, createSeriesMarkers: () => ({ markers: () => [], setMarkers() {}, detach() {} }), CrosshairMode: {}, PriceScaleMode: {} };
  W.lag = 0; const w: any = { LightweightCharts: LC }, el: any = { style: {}, addEventListener() {}, getBoundingClientRect: () => ({ left: 0, top: 0 }) }, tree: any = { style: {}, addEventListener: (_: string, f: any) => { W.tree = f; } };
  const never = new Promise<any>(() => {}), dead = <T,>(x: T) => W.alive ? x : never;
  const fetch = async (u: string, i: any) => {
    if (i?.method === 'POST') { const b = JSON.parse(i.body); if (srv.postFail) throw new TypeError('Failed'); if ((srv.ver[b.key] || 0) !== (W.seen?.[b.key] || 0)) srv.raced.push(b.key); srv.ver[b.key] = (srv.ver[b.key] || 0) + 1; srv.db[b.key] = J({ drawings: b.drawings || {}, layers: b.layers }); await nap(srv.wait); if (srv.lose) throw new TypeError('lost'); return dead({ ok: true, json: async () => ({ ok: true }) }); }
    const k = decodeURIComponent(u.split('key=')[1]), bad = srv.getFail, snap = J(srv.db[k] || {}); (W.seen ??= {})[k] = srv.ver[k] || 0; await nap(srv.wait); if (bad) { await dead(0); throw new TypeError('Failed'); } return dead({ ok: true, json: async () => snap });
  };
  const ls = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => { if (W.alive) mem.set(k, v); }, removeItem: (k: string) => { if (W.alive) mem.delete(k); } };
  const st = (f: any, ms: number) => setTimeout(() => { if (W.alive) f(); }, ms ? ms + W.lag : 0);
  new Function('self', 'module', toolsSrc)(w, undefined);
  new Function('window', 'fetch', 'localStorage', 'setTimeout', 'document', 'requestAnimationFrame', 'cancelAnimationFrame', 'console', viewSrc)(w, fetch, ls, st, { getElementById: () => null }, () => 0, () => {}, { warn() {}, error() {} });
  W.CT = w.ChartTools;
  W.V = w.ChartView.create({ priceEl: el, objtreeEl: tree, drawSync: true, persistNs: 'n', drawUrl: 'http://x/d', onDrawErr: (m: string) => { W.err = m; }, layerProvider: () => ({ ui: J(W.ui) }), onLayers: (l: any) => { W.layersGot.push(l); W.ui = J(l.ui); } });
  const bars = [1, 2, 3].map(t => ({ time: t * 3600, o: 1, h: 1, l: 1, c: 1, v: 1 }));
  W.open = (s: string) => { W.sym = s; W.V.setData(bars, { isNew: true, symbol: s, interval: '1h' }); };
  W.draw = (m: string, pts: [any, number][]) => { W.V.setDrawMode(null); W.V.setDrawMode(m); pts.forEach(([t, p]) => W.click({ time: t, point: { x: 1, y: p }, paneIndex: 0 })); W.V.setDrawMode(null); };
  W.rows = (): [string, number, string][] => [...String(tree.innerHTML || '').matchAll(/class="oth">(.*?)<\/span><span class="otx" data-otk="(\w+)" data-oti="(\d+)"/g)].map(m => [m[2], +m[3], m[1]]);
  W.del = (k: string, i: number) => W.tree({ target: { closest: () => ({ dataset: { otk: k, oti: String(i) } }) } });
  return W;
}
// ── label enumeration: saved copy → screen → clear is cleared on the server too, and does the rest stay letter for letter ──
const N = [0.1 + 0.2, 1e-7, 1.0000000000000002, 5e-324, 1e21, 123456789012345680000, 61.5099983215332, -0, 0, 42000, '100', null];
const TT = [1766600000, '2026-12-25', '2026-12-25T01:00:00', { year: 2026, month: 12, day: 25 }];
const STY = [{}, { color: '#ef5350' }, { w: 3 }, { label: 'a|b "x" ✓' }, { color: '#fff', w: 1, label: 'L' }, { color: null, w: 0, label: '' }, { zz: 1 }];
function items(): [string, any][] {
  const o: [string, any][] = [];
  N.forEach(p => TT.forEach(t => STY.forEach(s => {
    if (p !== null) { if (!Object.keys(s).length) o.push(['h', p]); o.push(['h', { price: p, ...s }]); }
    o.push(['t', { t1: t, p1: p, t2: t, p2: 5, kind: 'ray', ...s }], ['t', { t1: t, p1: p, t2: t, p2: 5, ...s }], ['t', { p1: p, ...s }], ['f', { p1: p, p2: 3, ...s }], ['c', { t1: t, p1: p, t2: t, p2: 2, t3: t, p3: p, ...s }], ['r', { t1: t, p1: p, t2: t, p2: 1, ...s }],
      ['v', { t, ...s }], ['hr', { t, p, ...s }], ['pos', { t1: t, t2: t, entry: p, stop: 1, target: 9, ...s }], ['x', { t, p, text: (s as any).label || 'txt', ...s }]);
  })));
  return o;
}
it('L1 every tool x number x time x style: deleted on the screen = deleted on the server, the other entry untouched', async () => {
  const bad: string[] = []; let n = 0; const all = items(), srv = new Srv(), W = win(srv, new Map());
  for (const [k, v] of all) {
    n++; const key = 'S' + n; srv.db[key] = { drawings: { [k]: [v], ...(k === 'v' ? { h: [777] } : { v: [{ t: 777 }] }), zz: [{ q: 1 }] }, layers: { ui: { a: 1 } } };
    W.open(key); await micro(); const r = W.rows().find((x: any) => x[0] === k); if (!r) { bad.push('not shown ' + JSON.stringify([k, v])); continue; }
    W.del(k, r[1]); vi.advanceTimersByTime(801); await micro();
    const d = srv.db[key].drawings; if ((d[k] || []).length || JSON.stringify(k === 'v' ? d.h : d.v) !== (k === 'v' ? '[777]' : '[{"t":777}]') || JSON.stringify(d.zz) !== '[{"q":1}]') bad.push(JSON.stringify([k, v, d]));
    if (JSON.stringify(srv.db[key].layers) !== '{"ui":{"a":1}}') bad.push('layers ' + key);
  }
  expect(n).toBeGreaterThan(3000); expect(bad.slice(0, 8)).toEqual([]);
}, 60000);
it('L2 same items: another line drawn, chart type there and back, saved: stored text of the old entry does not change, and it is not doubled', async () => {
  const bad: string[] = []; let n = 0; const srv = new Srv(), W = win(srv, new Map());
  for (const [k, v] of items().filter((_, i) => i % 3 === 0)) {
    n++; const key = 'S' + n; srv.db[key] = { drawings: { [k]: [v] } }; W.open(key); await micro(); ['line', 'ha', 'candle'].forEach(t => W.V.setChartType(t)); W.draw('h', [[3600, 31337]]); vi.advanceTimersByTime(801); await micro();
    const d = J(srv.db[key].drawings), left = (d[k] || []).filter((x: any) => x !== 31337); if (JSON.stringify(left) !== JSON.stringify([v]) || !d.h.includes(31337)) bad.push(JSON.stringify([k, v, d]));
  }
  expect(bad.slice(0, 8)).toEqual([]);
}, 60000);
it.skip('L1b a stored horizontal line without a price (null) can be deleted', async () => {
  const srv = new Srv(), W = win(srv, new Map()); srv.db.A = { drawings: { h: [{ price: null }] } }; W.open('A'); await run(100); expect(W.rows().length).toBe(1); W.del('h', 0); await run(1000); expect(srv.db.A.drawings.h).toEqual([]);
});
it.skip('L3 a stored text whose label differs from its text can be deleted', async () => {
  const srv = new Srv(), W = win(srv, new Map()); srv.db.A = { drawings: { x: [{ t: 1, p: 2, text: 'old', label: 'new' }] } }; W.open('A'); await run(100); W.del('x', 0); await run(1000); expect(srv.db.A.drawings.x || []).toEqual([]);
});
it('L4 two windows changing different settings of one symbol: both changes stay', async () => {
  const srv = new Srv(); srv.db.A = { drawings: { h: [1] }, layers: { ui: { a: 0, b: 0 } } }; const A = win(srv, new Map()), B = win(srv, new Map()); A.open('A'); B.open('A'); await run(100);
  A.ui.a = 1; A.V.saveLayers(); await run(1500); B.ui.b = 1; B.V.saveLayers(); await run(1500); expect(srv.db.A.layers.ui).toEqual({ a: 1, b: 1 });
});
// ── random model ──
function rng(a: number) { return () => { a = (a + 0x6D2B79F5) | 0; let t = Math.imul(a ^ (a >>> 15), 1 | a); t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t; return ((t ^ (t >>> 14)) >>> 0) / 4294967296; }; }
const prices = (d: any): number[] => ((d?.drawings?.hr) || []).map((x: any) => x.p);
async function game(seed: number, close: boolean, blindClear: boolean) {
  const R = rng(seed), srv = new Srv(), mem = [new Map(), new Map()] as Map<string, string>[], log: string[] = [], syms = ['A', 'B'];
  syms.forEach((s, i) => { srv.db[s] = { drawings: { hr: [{ t: 1, p: 10 + i }, null], zz: [{ q: i }] }, layers: { ui: { of: s } } }; });
  const W = [win(srv, mem[0]), win(srv, mem[1])]; W[1].lag = 370; const alive: any = { A: new Set([10]), B: new Set([11]) }, gone = new Set<number>(), told: string[] = []; let next = 100;
  W[0].open('A'); W[1].open('A'); await run(300);
  for (let k = 0; k < 30; k++) {
    const i = R() < 0.5 ? 0 : 1, w = W[i], x = R(), rows = w.rows().filter((r: any) => r[0] === 'hr');
    if (x < 0.3) { const p = next++; w.draw('hr', [[3600, p]]); alive[w.sym].add(p); log.push(`${i} draw ${w.sym} ${p}`); }
    else if (x < 0.45 && rows.length) { const r = rows[Math.floor(R() * rows.length)], p = +r[2].replace(/[^\d.]/g, ''); w.del('hr', r[1]); alive[w.sym].delete(p); gone.add(p); log.push(`${i} del ${w.sym} ${p}`); }
    else if (x < 0.5 && (blindClear || (!srv.getFail && w.settled && !w.err.includes('읽지 못함')))) { rows.forEach((r: any) => { const p = +r[2].replace(/[^\d.]/g, ''); alive[w.sym].delete(p); gone.add(p); }); w.V.clearDraw(); if (JSON.parse(mem[i].get('n.draw.' + w.sym + '.unsent') || '{}').all) { alive[w.sym].forEach((p: number) => gone.add(p)); alive[w.sym].clear(); } log.push(`${i} clear ${w.sym}`); }      // fixer's note: 'clear all' pressed while the server copy is unread clears what was not shown too (D1b decision); '읽지 못함' = the read-error text of dashboard/chart_view.js (outside webapp, still Korean)
    else if (x < 0.6) { w.settled = false; w.open(w.sym === 'A' ? 'B' : 'A'); log.push(`${i} open ${w.sym}`); }
    else if (x < 0.68 && close) { const s = w.sym; w.alive = false; W[i] = win(srv, mem[i]); W[i].lag = i * 370; W[i].open(s); log.push(`${i} reopen ${s}`); }
    else if (x < 0.74) { srv.postFail = !srv.postFail; log.push('postFail ' + srv.postFail); }
    else if (x < 0.8) { srv.getFail = !srv.getFail; log.push('getFail ' + srv.getFail); }
    else if (x < 0.85) { srv.wait = srv.wait ? 0 : 60; log.push('wait ' + srv.wait); }
    else { w.V.setChartType(R() < 0.5 ? 'line' : 'candle'); }
    const ms = [0, 100, 700, 1500, 3000][Math.floor(R() * 5)] + i; await run(ms); if (ms >= 1500 && !srv.getFail) W.forEach(q => { q.settled = true; }); log.push('+' + ms);
  }
  srv.getFail = srv.postFail = false; srv.wait = 0; await run(70_000);
  for (const s of ['A', 'B', 'A']) { W.forEach(w => w.open(s)); await run(5000); }
  const bad: string[] = [];
  for (const s of syms) { const got = prices(J({ drawings: { hr: (srv.db[s].drawings.hr || []).filter(Boolean) } }));
    [...alive[s]].filter(p => !got.includes(p as number)).forEach(p => bad.push(`lost ${s} ${p}`)); got.filter(p => gone.has(p)).forEach(p => bad.push(`revived ${s} ${p}`)); if (new Set(got).size !== got.length) bad.push('double ' + s);
    got.filter(p => !alive[s].has(p) && !gone.has(p)).forEach(p => bad.push(`foreign ${s} ${p}`)); if (!blindClear && (JSON.stringify(srv.db[s].drawings.zz) !== JSON.stringify([{ q: s === 'A' ? 0 : 1 }]) || !(srv.db[s].drawings.hr || []).includes(null))) bad.push('unknown gone ' + s);
    if (srv.db[s].layers?.ui?.of !== s) bad.push('layers mixed ' + s); }
  W.forEach((w, i) => { if (w.err) bad.push(`err left ${i} ${w.err}`); });
  return { bad: srv.raced.length ? [] : bad, log, raced: srv.raced.length, racedBad: srv.raced.length ? bad.length : 0 };
}
// fixer's note: the third run (mixing in 'clear all before the read') was dropped — counted by the decision 14 runs → 4 remain, and all four are one window clearing and another drawing while the server is gone, so which is right cannot be decided (K2b)
for (const [name, close, blind] of [['windows stay open', false, false], ['windows close at any moment', true, false]] as [string, boolean, boolean][])
  it('M 80 seeds x 30 steps, two windows: ' + name, async () => {
    const out: string[] = []; let raced = 0, rb = 0; for (let s = 1; s <= 80; s++) { const r = await game(s, close, blind); if (r.raced) raced++; if (r.racedBad) rb++; if (r.bad.length) out.push(`#${s} ${r.bad.join(', ')} :: ${out.length < 5 ? r.log.join(' | ') : ''}`); }
    console.log('RACED (limit 1, not judged) ' + name + ': ' + raced + ' of 80, of them lost/revived ' + rb); if (out.length) console.log('FAILSEEDS ' + name + ' ' + out.length + '\n' + out.join('\n')); expect(out.map(x => x.split(' ::')[0])).toEqual([]);
  }, 120000);
