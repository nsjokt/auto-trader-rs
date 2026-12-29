// qa19 screen: own random-order model — chart_view.js with an empty library, a fake server, two windows (separate modules, separate stores), lines + settings.
// Rules: F1 a field changed by one window only = its last value is stored. F2 changed by both = one of the two last values. F3 changed by nobody = as at the start.
// D1 a line drawn and not deleted is stored once. D2 a deleted line is not. D3 a line of the start that nobody deleted stays. A write that fell between read and write of the other window (known limit 1) is counted, not judged.
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import toolsSrc from '../../../dashboard/chart_tools.js?raw';
import viewSrc from '../../../dashboard/chart_view.js?raw';
beforeEach(() => { vi.useFakeTimers(); vi.setSystemTime(Date.UTC(2026, 11, 25)); }); afterEach(() => { vi.useRealTimers(); });
const cp = (x: any) => JSON.parse(JSON.stringify(x));
const spin = async () => { for (let i = 0; i < 30; i++) await Promise.resolve(); };
const go = async (ms: number) => { await spin(); while (ms > 0) { const s = Math.min(50, ms); vi.advanceTimersByTime(s); ms -= s; await spin(); } };
const sleep = (ms: number) => (ms ? new Promise(r => setTimeout(r, ms)) : Promise.resolve());
type Srv = { db: any; readBad: boolean; writeBad: boolean; answerLost: boolean; lat: number; ver: any; race: Set<string> };
const FIELDS: [string, (u: any) => any, (u: any, v: any) => void][] = [
  ['chartType', u => u.chartType, (u, v) => { u.chartType = v; }], ['logScale', u => u.logScale, (u, v) => { u.logScale = v; }],
  ['show.rsi', u => u.show.rsi, (u, v) => { u.show = { ...u.show, rsi: v }; }], ['show.bb', u => u.show.bb, (u, v) => { u.show = { ...u.show, bb: v }; }],
  ['CFG.rsi', u => u.CFG.rsi, (u, v) => { u.CFG = { ...u.CFG, rsi: v }; }], ['CFG.fast', u => u.CFG.fast, (u, v) => { u.CFG = { ...u.CFG, fast: v }; }], ['CFG.slow', u => u.CFG.slow, (u, v) => { u.CFG = { ...u.CFG, slow: v }; }]];
const ui0 = (s: string) => ({ chartType: 'ct' + s, logScale: 'log' + s, show: { rsi: 'r' + s, bb: 'b' + s }, CFG: { rsi: 'cr' + s, fast: 'cf' + s, slow: 'cs' + s } });
function open(srv: Srv, mem: Map<string, string>, drift: number) {
  const w: any = { live: true, msg: '', ui: ui0('X'), sym: '' };
  const series = (): any => new Proxy({ options: () => ({ priceFormat: { precision: 2 } }), createPriceLine: (o: any) => ({ o, applyOptions() {} }), coordinateToPrice: (y: number) => y, priceToCoordinate: (p: number) => p, getPane: () => ({ setHeight() {} }) } as any, { get: (t, k) => t[k] ?? (t[k] = () => {}), set: (t, k, v) => { t[k as any] = v; return true; } });
  let click: any, treeClick: any;
  const chart = { addSeries: series, removeSeries() {}, panes: () => [1], priceScale: () => ({ applyOptions() {} }), subscribeCrosshairMove() {}, subscribeClick: (f: any) => { click = f; }, timeScale: () => ({ fitContent() {}, timeToCoordinate: (t: any) => +t, getVisibleLogicalRange: () => null, setVisibleLogicalRange() {} }) };
  const G: any = { LightweightCharts: { createChart: () => chart, createSeriesMarkers: () => ({ markers: () => [], setMarkers() {}, detach() {} }), CrosshairMode: {}, PriceScaleMode: {} } };
  const seen: any = {}, gate = (v: any) => (w.live ? v : new Promise(() => {}));
  const net = async (u: string, i: any) => {
    if (!i) { const k = decodeURIComponent(u.split('key=')[1]), bad = srv.readBad, body = cp(srv.db[k] ?? {}); seen[k] = srv.ver[k] ?? 0; await sleep(srv.lat); await gate(0); if (bad) throw new TypeError('no net'); return { ok: true, json: async () => body }; }
    const b = JSON.parse(i.body); if (srv.writeBad) { await sleep(srv.lat); await gate(0); return { ok: false, status: 503, json: async () => ({ detail: 'busy' }) }; }
    if ((srv.ver[b.key] ?? 0) !== seen[b.key]) srv.race.add(b.key); srv.ver[b.key] = (srv.ver[b.key] ?? 0) + 1; srv.db[b.key] = cp({ drawings: b.drawings, layers: b.layers }); const lost = srv.answerLost; await sleep(srv.lat); await gate(0); if (lost) throw new TypeError('cut'); return { ok: true, json: async () => ({ ok: true }) };
  };
  const ls = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => { if (w.live) mem.set(k, v); }, removeItem: (k: string) => { if (w.live) mem.delete(k); } };
  new Function('self', 'module', toolsSrc)(G, undefined);
  new Function('window', 'fetch', 'localStorage', 'setTimeout', 'document', 'requestAnimationFrame', 'cancelAnimationFrame', 'console', viewSrc)(G, net, ls, (f: any, ms: number) => setTimeout(() => { if (w.live) f(); }, ms ? ms + drift : 0), { getElementById: () => null }, () => 0, () => {}, { warn() {}, error() {} });
  const tree: any = { style: {}, addEventListener: (_: string, f: any) => { treeClick = f; } };
  // like the page: settings of a record are laid over the screen, then the effect calls saveLayers(true) a moment later
  const V = G.ChartView.create({ priceEl: { style: {}, addEventListener() {}, getBoundingClientRect: () => ({ left: 0, top: 0 }) }, objtreeEl: tree, drawSync: true, persistNs: 'q', drawUrl: 'http://x/d', onDrawErr: (m: string) => { w.msg = m; }, layerProvider: () => ({ ui: w.ui }),
    onLayers: (l: any) => { const u = l.ui ?? {}; Promise.resolve().then(() => { w.ui = { ...w.ui, ...u, show: { ...w.ui.show, ...u.show }, CFG: { ...w.ui.CFG, ...u.CFG } }; V.saveLayers(true); }); } });
  const bars = [1, 2, 3].map(t => ({ time: t * 3600, o: 1, h: 1, l: 1, c: 1, v: 1 }));
  w.go = (s: string) => { w.sym = s; V.setData(bars, { isNew: true, symbol: s, interval: '1h' }); };
  w.set = (f: number, v: any) => { w.ui = { ...w.ui }; FIELDS[f][2](w.ui, v); V.saveLayers(false); };
  w.line = (p: number) => { V.setDrawMode('hr'); click({ time: 3600, point: { x: 1, y: p }, paneIndex: 0 }); V.setDrawMode(null); };
  w.lines = () => [...String(tree.innerHTML || '').matchAll(/class="oth">(.*?)<\/span><span class="otx" data-otk="hr" data-oti="(\d+)"/g)].map(m => [+m[2], +m[1].replace(/[^\d.]/g, '')]);
  w.del = (i: number) => treeClick({ target: { closest: () => ({ dataset: { otk: 'hr', oti: String(i) } }) } });
  return w;
}
const rand = (s: number) => () => { s = Math.imul(s ^ (s >>> 15), 2246822519) + 0x9E3779B9 | 0; const t = Math.imul(s ^ (s >>> 13), 3266489917); return ((t ^ (t >>> 16)) >>> 0) / 2 ** 32; };
async function play(seed: number, closing: boolean) {
  const r = rand(seed * 7919), srv: Srv = { db: {}, readBad: false, writeBad: false, answerLost: false, lat: 0, ver: {}, race: new Set() }, S = ['A', 'B'], mem = [new Map(), new Map()] as Map<string, string>[], log: string[] = [];
  S.forEach((s, i) => { srv.db[s] = { drawings: { hr: [{ t: 1, p: 11 + i }] }, layers: { ui: ui0(s) } }; });
  const W = [open(srv, mem[0], 0), open(srv, mem[1], 370)], keep: any = { A: new Set([11]), B: new Set([12]) }, gone = new Set<number>(), last: any = { A: {}, B: {} }; let n = 1000;
  W.forEach(w => w.go('A')); await go(200);
  for (let k = 0; k < 32; k++) {
    const i = r() < 0.5 ? 0 : 1, w = W[i], x = r();
    if (x < 0.36) { const f = Math.floor(r() * FIELDS.length), hist = last[w.sym][f]?.[i]; let v: any = r() < 0.25 && hist?.was !== undefined ? hist.was : 'v' + n++; const cur = FIELDS[f][1](w.ui); if (v === cur) v = 'v' + n++; w.set(f, v); (last[w.sym][f] ??= {})[i] = { v, was: cur }; log.push(`${i} ${w.sym}.${FIELDS[f][0]}=${v}`); }
    else if (x < 0.52) { const p = n++; w.line(p); keep[w.sym].add(p); log.push(`${i} ${w.sym} line ${p}`); }
    else if (x < 0.6) { const l = w.lines(); if (l.length) { const [j, p] = l[Math.floor(r() * l.length)]; w.del(j); keep[w.sym].delete(p); gone.add(p); log.push(`${i} ${w.sym} del ${p}`); } }
    else if (x < 0.72) { w.go(w.sym === 'A' ? 'B' : 'A'); log.push(`${i} go ${w.sym}`); }
    else if (x < 0.8) { if (closing) { const s = w.sym; w.live = false; W[i] = open(srv, mem[i], i * 370); W[i].go(s); log.push(`${i} reopen ${s}`); } }
    else if (x < 0.86) { srv.readBad = !srv.readBad; log.push('readBad ' + srv.readBad); }
    else if (x < 0.92) { srv.writeBad = !srv.writeBad; log.push('writeBad ' + srv.writeBad); }
    else if (x < 0.96) { srv.lat = srv.lat ? 0 : [40, 400, 1500][Math.floor(r() * 3)]; log.push('lat ' + srv.lat); }
    else { vi.setSystemTime(Date.now() + 2 * 36e5); log.push('2h later'); }
    const ms = [0, 60, 500, 900, 2500][Math.floor(r() * 5)]; await go(ms); log.push('+' + ms);
  }
  Object.assign(srv, { readBad: false, writeBad: false, lat: 0 }); await go(66_000); for (const s of ['A', 'B', 'A']) { W.forEach(w => w.go(s)); await go(3000); }
  const bad: string[] = []; let judged = 0;
  for (const s of S) {
    if (srv.race.has(s)) continue; judged++;
    const u = srv.db[s].layers.ui, got = (srv.db[s].drawings.hr || []).map((d: any) => d.p);
    FIELDS.forEach(([name, get], f) => { const c = last[s][f], v = get(u), ok = c ? Object.values(c).map((q: any) => q.v) : [get(ui0(s))]; if (!ok.includes(v)) bad.push(`${c ? 'F1/2' : 'F3'} ${s}.${name}=${v} want ${ok}`); });
    keep[s].forEach((p: number) => { if (got.filter((q: number) => q === p).length !== 1) bad.push(`D1 ${s} ${p}`); }); got.forEach((p: number) => { if (gone.has(p)) bad.push(`D2 ${s} ${p}`); else if (!keep[s].has(p)) bad.push(`foreign ${s} ${p}`); });
    W.forEach((w, i) => { if (s === 'A' && JSON.stringify(FIELDS.map(q => q[1](w.ui))) !== JSON.stringify(FIELDS.map(q => q[1](u)))) bad.push(`screen ${i} differs from the record of A`); });
  }
  W.forEach((w, i) => { if (w.msg) bad.push(`message left ${i} ${w.msg}`); });
  return { bad, log, judged };
}
for (const closing of [false, true]) it(`R 100 seeds x 32 steps, two windows${closing ? ', closed and opened at any moment' : ''}`, async () => {
  const out: string[] = []; let judged = 0; for (let s = 1; s <= 100; s++) { const g = await play(s + (closing ? 1000 : 0), closing); judged += g.judged; if (g.bad.length) out.push(`#${s} ${g.bad.join('; ')}\n   ${g.log.join(' | ')}`); }
  console.log(`judged ${judged} of 200 records; failing seeds ${out.length}\n` + out.slice(0, 4).join('\n')); expect(judged).toBeGreaterThan(100); expect(out.map(x => x.split('\n')[0])).toEqual([]);
}, 120000);
