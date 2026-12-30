/* chart_view.js — the chart view shared by coins and stocks (2026-07-03)
 *
 * This module owns: one Lightweight Charts v5 chart with several panes · candles, line, Heikin-Ashi · volume · log scale ·
 *   indicators computed by the server's registry (overlays + oscillators in panes made when first needed) ·
 *   drawings (registry = chart_tools.js; list, preview, delete the nearest, kept per symbol) · legend and crosshair.
 * The host page owns: fetching data · choosing symbol and exchange · strategy and bot overlays · price alerts · loading older bars · replay · the two-market split view.
 *
 *   const view = ChartView.create({
 *     priceEl,                     // required: DOM element of the chart
 *     legendEl, objtreeEl, indEditEl,   // optional: DOM elements beside it
 *     computeUrl='/api/indicators/compute',       // address of the server's indicator registry
 *     drawSync=false, drawUrl='/api/tv/drawings', // optional: keep drawings on the server (off = localStorage only)
 *     persistNs='chart',           // localStorage namespace
 *     timeMode='unix',             // 'unix' (continuous axis, coins) | 'date' ('YYYY-MM-DD', gaps between sessions closed)
 *     tr(english, slots) => text   // optional: the page's translation; without it every text is English
 *     onIndErr([[indicator, cause], …]){}       // optional: indicators the server could not compute (empty list = all fine, indicator '' = all of them)
 *     onLegend(candle){}           // optional: own legend instead of the built-in one
 *   });
 *   view.setData(candles, {isNew, symbol, interval});  // candles=[{time,o,h,l,c,v}], time as the chart library takes it
 *   view.setShow(key,on) · view.setParam(key,field,val) · view.setColor(key,color)
 *   view.setChartType('candle'|'line'|'ha') · view.setLog(on)
 *   view.setDrawMode(<key of MODES in chart_tools.js>|'measure'|'alert'|null) · view.clearDraw()
 *   view.chart() // the library's chart (the host syncs other charts with it)
 *
 * Indicator keys (the host shows a part of them):
 *   overlays: ma1 ma2 ema bb dc sar vwap st   oscillators (own pane): rsi macd adx stoch atr obv cci willr mfi xr
 */
(function () {
  const LC = window.LightweightCharts;
  if (!LC) { console.error('[chart_view] LightweightCharts (v5) is not loaded'); return; }
  const CT = window.ChartTools;      // registry of drawing tools (dashboard/chart_tools.js — the address /chart_view.js sends it in front of this file)
  if (!CT) { console.error('[chart_view] ChartTools (chart_tools.js) is not loaded'); return; }
  const tr = (s, v) => CT.tr(s, v);
  const said = new Set(), lost = (what, e) => { if (!said.has(what)) { said.add(what); console.warn('[chart_view] failed: ' + what, e); } };      // one piece of a drawing failed — the chart goes on, said once per kind (some callers run every frame)

  // ── Saving drawings: the changes the server has not confirmed yet, one set per symbol. They stay when the page is left and go only after a successful save ──
  // The list on the screen is never sent whole: right before sending, the server's copy is read and only what this page did is put onto it (ops = added and removed, all = when 'clear all' was pressed, ui = the screen settings that were changed).
  // Sending it whole deleted what another window had drawn (S-A), brought back what was deleted (S-B, S-D) and deleted old drawings that could not be read (D1) — one root.
  // Sending the settings whole let one change of the bar type, on a symbol whose copy could not be read, overwrite it with all indicators of the symbol before (R2-A)
  // shortcut: a save of another window between this read and this write (usually tens of ms, longer when reading is slow) is overwritten — once several people draw together, let the server take the changes and apply them
  const PEND = {};
  let drawView = null;      // the view on the screen {note, saved} — one view at a time saves drawings
  const pendErr = () => Object.values(PEND).map(p => p.err && p.err()).filter(Boolean);
  const okDraw = r => (r.ok ? r : Promise.resolve().then(() => r.json()).catch(e => ({ error: '(' + tr('the cause could not be read: {why}', { why: e.message }) + ')' })).then(d => { throw new Error('HTTP ' + r.status + (d && d.error ? ': ' + d.error : '')); }));      // with the cause the server gave
  const readDraw = p => fetch(p.url + '?ns=' + encodeURIComponent(p.ns) + '&key=' + encodeURIComponent(p.key)).then(okDraw).then(r => r.json());
  const drawOf = s => (s && s.drawings) || s || {};
  const layersOf = s => (s && s.layers && (s.layers.ui || s.layers.strategy) ? s.layers : null);
  const isObj = x => !!x && typeof x === 'object';
  const uiDiff = (a, b) => { const o = {}; Object.keys(b).forEach(k => { const x = (a || {})[k], y = b[k]; if (!isObj(y)) { if (x !== y) o[k] = y; return; } const d = uiDiff(x, y); if (Object.keys(d).length) o[k] = d; }); return o; };
  const uiPut = (a, d) => { const o = Object.assign({}, a); Object.keys(d).forEach(k => { o[k] = isObj(d[k]) ? uiPut(o[k], d[k]) : d[k]; }); return o; };
  const uiOn = (l, p) => (p && p.ui ? Object.assign({}, l || p.layers, { ui: uiPut((l || p.layers || {}).ui, p.ui) }) : l);      // onto the saved settings, only the fields that were not sent yet
  function sendDraw(id) {
    const p = PEND[id]; if (!p) return;
    let v, all; p.busy = true;
    readDraw(p).then(s => {
      v = p.v; all = p.all;
      const has = CT.hasAny(drawOf(s));
      if (!has && !p.copy) return;      // only a screen setting changed and this symbol has no saved copy — none is made for settings alone
      return fetch(p.url, { method: 'POST', headers: { 'Content-Type': 'application/json' },      // nothing on the server: everything on the screen is new
        body: JSON.stringify({ ns: p.ns, key: p.key, drawings: CT.apply(has ? drawOf(s) : p.copy, p.ops, p.all), layers: uiOn(layersOf(s), p) || p.layers }) }).then(okDraw);
    }).then(() => { p.tries = 0; if (p.all === all) p.all = 0; if (p.v === v) { delete PEND[id]; p.done(); if (drawView) drawView.saved(id); } })
      .catch(e => { p.tries++; const v = { sym: p.key, why: e.message }; p.err = () => (p.copy ? tr('{sym}: the drawings could not be saved to the server — {why} · sent again while this screen is open', v) : tr('{sym}: the screen settings could not be saved to the server — {why} · sent again while this screen is open', v)); })
      .finally(() => { p.busy = false; if (drawView) drawView.note(); if (PEND[id] === p) p.timer = setTimeout(() => sendDraw(id), p.tries ? Math.min(60, 5 * 2 ** (p.tries - 1)) * 1000 : 0); });
  }
  function queueDraw(id, o) {
    const p = PEND[id] || (PEND[id] = { v: 0, tries: 0, ops: {} }), ops = o.all ? {} : p.ops;
    Object.keys(o.ops || {}).forEach(t => { delete ops[t]; ops[t] = o.ops[t]; });      // the last thing done to a drawing wins
    if (p.ui && o.ui) o.ui = uiPut(p.ui, o.ui);
    Object.assign(p, o, { ops }); p.v++;
    // saves of one symbol go one after another, so a late one cannot overwrite a newer one (D8). One that is under way is followed by the next
    if (!p.busy) { clearTimeout(p.timer); p.timer = setTimeout(() => sendDraw(id), 800); }
    return p;
  }

  // markers of a series in v5 = a plugin, one per series
  const _mkPlugins = new WeakMap();
  // Axis and crosshair text = Korean time, like every other time on the screens. The bars keep their UTC seconds: markers and saved drawings use them.
  // dateOnly() = bars without a time of day (daily, weekly, monthly stock bars): the date only — a time would invent a '09:00'.
  // The month follows the language chosen on the screen (the page's lang attribute), not the browser's.
  function timeText(dateOnly) {
    const kst = t => new Date((t + 9 * 3600) * 1000).toISOString();
    return {
      cross: t => { const s = kst(t); return dateOnly() ? s.slice(0, 10) : `${s.slice(0, 10)} ${s.slice(11, t % 60 ? 19 : 16)} KST`; },
      tick: (t, type) => { const s = kst(t); return type === 0 ? s.slice(0, 4) : type === 1 ? new Date(s).toLocaleString(document.documentElement.lang || 'en', { month: 'short', timeZone: 'UTC' }) : type === 2 ? `${+s.slice(8, 10)}` : dateOnly() ? '' : s.slice(11, type === 4 ? 19 : 16); },
    };
  }
  // Decimals of the price scale: 1 and up = 2, below that about 4 significant digits — the same rule as pricePrecision of webapp chartModel (a test compares them)
  function fitPrice(series, price) {
    const d = !(price > 0) || price >= 1 ? 2 : Math.min(10, Math.ceil(-Math.log10(price)) + 3);
    if (series.options().priceFormat.precision !== d) series.applyOptions({ priceFormat: { type: 'price', precision: d, minMove: +`1e-${d}` } });      // 10 ** -4 is 0.00009999… in old V8, and the library then prints 0.2054 as 0.9995
  }
  function setMarkers(series, arr) {
    let h = _mkPlugins.get(series);
    if (!h) { h = LC.createSeriesMarkers(series, arr || []); _mkPlugins.set(series, h); }
    else h.setMarkers(arr || []);
  }

  // Indicator defaults (all of them); the host can override a part when creating the view.
  function defaultInd() {
    return {
      ma1: { show: false, period: 50, ma_type: 'SMA', color: '#f0b90b' },
      ma2: { show: false, period: 200, ma_type: 'SMA', color: '#bb86fc' },
      ema: { show: false, period: 20, color: '#26c6da' },
      bb: { show: false, period: 20, std: 2, color: 'rgba(120,123,134,0.6)' },
      dc: { show: false, period: 30 },
      sar: { show: false, start: 0.02, inc: 0.02, max: 0.2 },
      vwap: { show: false, period: 20 },
      st: { show: false, period: 10, multiplier: 3 },
      rsi: { show: false, period: 14 },
      macd: { show: false, fast: 12, slow: 26, signal: 9 },
      adx: { show: false, period: 14 },
      stoch: { show: false, k: 14, smooth: 3, d: 3 },
      atr: { show: false, period: 14 },
      obv: { show: false },
      cci: { show: false, period: 20 },
      willr: { show: false, period: 14 },
      mfi: { show: false, period: 14 },
      xr: { show: false },
    };
  }
  const OVERLAYS = ['ma1', 'ma2', 'ema', 'bb', 'dc', 'sar', 'vwap', 'st'];
  const OSCS = ['rsi', 'macd', 'adx', 'stoch', 'atr', 'obv', 'cci', 'willr', 'mfi', 'xr'];

  function create(opts) {
    const O = opts || {};
    const priceEl = O.priceEl;
    if (!priceEl) { console.error('[chart_view] priceEl is required'); return null; }
    if (O.tr) CT.tr = O.tr;
    const $ = id => document.getElementById(id);
    const computeUrl = O.computeUrl || '/api/indicators/compute';
    const timeMode = O.timeMode || 'unix';
    const NS = O.persistNs || 'chart';
    const legendEl = O.legendEl || null, objtreeEl = O.objtreeEl || null;
    const indErr = l => { if (O.onIndErr) O.onIndErr(l); };

    // state of this view
    const S = {
      ind: Object.assign(defaultInd(), O.ind || {}),
      chartType: 'candle', logScale: false, volShow: true, skipInd: false,
      data: [], times: [], lastCandle: null, lastKey: '', curSym: '', curItv: '',
      drawMode: null, drawTmp: null, drawTmp2: null,
      drawings: CT.empty(), drawPts: [],
      measureA: null,
      cPrice: null, sCandle: null, sLine: null, sVol: null,
      ov: {}, osc: {}, _indFp: '', _indSeq: 0, _indOk: 0, _indOf: '',
    };

    // time → number, for extending lines. unix = as it is, date = 'YYYY-MM-DD' → Date (extending is exact in unix mode only)
    function toNum(tm) {
      if (typeof tm === 'number') return tm;
      const s = '' + tm;
      return Math.floor(new Date(s.length <= 10 ? s + 'T00:00:00Z' : (s.endsWith('Z') ? s : s + 'Z')).getTime() / 1000);
    }
    function ld(vals) { const t = S.times; return t.map((tm, i) => vals[i] == null ? { time: tm } : { time: tm, value: vals[i] }); }
    function heikinAshi(o) {
      const r = []; let pho, phc;
      for (let i = 0; i < o.length; i++) {
        const x = o[i], hc = (x.o + x.h + x.l + x.c) / 4, ho = i === 0 ? (x.o + x.c) / 2 : (pho + phc) / 2;
        r.push({ o: ho, h: Math.max(x.h, ho, hc), l: Math.min(x.l, ho, hc), c: hc }); pho = ho; phc = hc;
      }
      return r;
    }
    const addCandle = (o, p) => S.cPrice.addSeries(LC.CandlestickSeries, o || {}, p);
    // When points of a series other than the bars change, or that series goes, the time axis gains or loses slots, but the library recounts the markers' slots only when the bar data changes → place them again.
    // Doing it caller by caller misses some (balance line → late indicator answer → saved drawings: 12-25 review RF-1, C-1, R-1), so it is done only in the two functions that create such series and the one that removes them
    const marks = () => { const h = S.markSer && _mkPlugins.get(S.markSer); return h ? h.markers() : []; };
    const reMark = () => { const a = marks(); if (a.length) setMarkers(S.markSer, a); };
    const putMarks = arr => { const s = priceSer(), h = S.markSer !== s && _mkPlugins.get(S.markSer); if (h) { h.detach(); _mkPlugins.delete(S.markSer); } setMarkers(S.markSer = s, arr); };      // markers belong to the series that is shown (candles or line) — on an empty candle series they are not drawn in a line chart
    const watch = s => { ['setData', 'update'].forEach(k => { const f = s[k].bind(s); s[k] = (...a) => { const r = f(...a); reMark(); return r; }; }); return s; };
    const addHist = (o, p) => watch(S.cPrice.addSeries(LC.HistogramSeries, o || {}, p));
    const addLine = (o, p) => watch(S.cPrice.addSeries(LC.LineSeries, o || {}, p));
    const rmSeries = s => { try { S.cPrice.removeSeries(s); } catch (e) { lost('removing a line', e); } reMark(); };

    // ── oscillators: a pane is made when first needed ──
    function ensureOsc(k) {
      if (S.osc[k]) return S.osc[k];
      const pi = S.cPrice.panes().length;
      const NO = { priceLineVisible: false, lastValueVisible: false };
      const A = o => addLine(Object.assign({}, NO, o), pi), H = o => addHist(Object.assign({}, NO, o), pi);
      let s;
      if (k === 'adx') s = { adx: A({ color: '#e0e0e0', lineWidth: 2 }), p: A({ color: '#26a69a', lineWidth: 1 }), n: A({ color: '#ef5350', lineWidth: 1 }) };
      else if (k === 'macd') s = { h: H({}), m: A({ color: '#2962ff', lineWidth: 1 }), s: A({ color: '#f0b90b', lineWidth: 1 }) };
      else if (k === 'rsi') s = { hi: A({ color: 'rgba(239,83,80,0.35)', lineWidth: 1, lineStyle: 2 }), lo: A({ color: 'rgba(38,166,154,0.35)', lineWidth: 1, lineStyle: 2 }), v: A({ color: '#e0e0e0', lineWidth: 2 }) };
      else if (k === 'stoch') s = { k: A({ color: '#2962ff', lineWidth: 1 }), d: A({ color: '#f0b90b', lineWidth: 1 }) };
      else if (k === 'atr') s = { v: A({ color: '#ff9800', lineWidth: 2 }) };
      else if (k === 'obv') s = { v: A({ color: '#9ccc65', lineWidth: 2 }) };
      else if (k === 'cci') s = { v: A({ color: '#26c6da', lineWidth: 2 }) };
      else if (k === 'willr') s = { v: A({ color: '#ab47bc', lineWidth: 2 }) };
      else if (k === 'mfi') s = { v: A({ color: '#ffa726', lineWidth: 2 }) };
      else if (k === 'xr') { const pct = { priceFormat: { type: 'percent' } }; s = { r: H({ ...pct, color: 'rgba(120,123,134,0.45)' }), v: A({ ...pct, color: '#ffca28', lineWidth: 2, lastValueVisible: true }) }; }      // columns = the real range, line = the range said before that bar opened
      else return null;
      try { Object.values(s)[0].getPane().setHeight(104); } catch (e) { lost('height of an indicator pane', e); }
      S.osc[k] = { s }; return S.osc[k];
    }
    function dropOsc(k) { const o = S.osc[k]; if (!o) return; Object.values(o.s).forEach(rmSeries); delete S.osc[k]; }

    // ── free shapes of the drawing tools (box, text, vertical line, ray, position) — how to draw = the tool's paint(d, P), P = bitmap coordinates ──
    class ShapePrimitive {
      constructor(d, paint) { this.d = d; this.paint = paint; }
      attached(pr) { this._c = pr.chart; this._s = pr.series; this._ru = pr.requestUpdate; } updateAllViews() {}
      paneViews() { const self = this; return [{ renderer() { return { draw(target) { target.useBitmapCoordinateSpace(sc => {
        if (!self._c) return; const ts = self._c.timeScale(), hr = sc.horizontalPixelRatio, vr = sc.verticalPixelRatio;
        const P = { x: t => { const v = ts.timeToCoordinate(t); return v == null ? null : v * hr; }, y: p => { const v = self._s.priceToCoordinate(p); return v == null ? null : v * vr; },
          hr, vr, W: sc.bitmapSize.width, H: sc.bitmapSize.height, ctx: sc.context };
        try { self.paint(self.d, P); } catch (e) { lost('drawing a shape', e); }
      }); } }; } }]; }
    }
    const _esc = s => ('' + (s == null ? '' : s)).replace(/[<>&"']/g, c => ({ '<': '&lt;', '>': '&gt;', '&': '&amp;', '"': '&quot;', "'": '&#39;' }[c]));
    const drawKey = () => NS + '.draw.' + (S.curSym || 'x');
    const drawSync = !!O.drawSync;   // kept on the server (/api/tv/drawings)
    const _syncUrl = O.drawUrl || '/api/tv/drawings';
    const drawId = () => _syncUrl + '|' + NS + '|' + S.curSym;
    let readErr = '';      // what is wrong on this screen (reading failed, bars without a symbol) — gone when the symbol changes. Failed saves are kept in PEND
    const drawSay = m => { readErr = m; drawView.note(); };
    if (drawSync) drawView = {
      note: () => { if (O.onDrawErr) O.onDrawErr([readErr, ...pendErr()].filter(Boolean).join(' · ')); },
      saved: id => { if (!S._drawReady && id === drawId()) loadDraw(); },      // something drawn while the copy could not be read is saved now — bring the server's older drawings onto the screen too
    };
    const LS = {      // this browser's copy — drawing must work even where storage is blocked
      get: k => { try { return localStorage.getItem(k); } catch (e) { return null; } },
      set: (k, v) => { try { if (v == null) localStorage.removeItem(k); else localStorage.setItem(k, v); } catch (e) { lost('saving in this browser', e); } },
      draw: () => { try { return JSON.parse(LS.get(drawKey()) || 'null'); } catch (e) { return null; } },
    };
    // ── drawings: what a tool does is in its entry (CT.TOOLS), here is what they share (add, remove, save, restore, choose, edit, list) ──
    // the saved format is the old one (CT.serialize): a style (color, w, label) only after an edit, an unedited horizontal line is a number
    function serializeDraw() { return CT.serialize(S.drawings); }
    function priceSer() { return S.chartType === 'line' ? S.sLine : S.sCandle; }
    function gfx(d) {      // drawing functions for the tools — a part = {kind, s, h}, removed by its kind
      return {
        unix: timeMode === 'unix',
        priceLine: o => { const s = priceSer(); return { kind: 'pl', s, h: s.createPriceLine(o) }; },
        line: (e, o) => {
          const ls = addLine(o), a = e.map(([time, value]) => ({ time, value }));
          if (a.length === 2 && toNum(a[0].time) > toNum(a[1].time)) a.reverse();
          ls.setData(a); return { kind: 'ser', h: ls };
        },
        ends: _lineEndpoints,
        prim: paint => { const s = priceSer(), pr = new ShapePrimitive(d, paint); s.attachPrimitive(pr); return { kind: 'prim', s, h: pr }; },
      };
    }
    function removeParts(d) {
      (d.parts || []).forEach(x => { try {
        if (x.kind === 'pl') x.s.removePriceLine(x.h); else if (x.kind === 'ser') rmSeries(x.h); else if (x.kind === 'prim') x.s.detachPrimitive(x.h);
      } catch (e) { lost('removing a shape', e); } });
    }
    function addShape(k, data, save) {
      const d = Object.assign({}, data);
      try { d.parts = CT.TOOLS[k].build(d, gfx(d)); } catch (e) {      // the library's click callback swallows exceptions
        console.error('[chart_view] drawing failed', k, e); if (save) return null;
        d.parts = [];      // one from the saved copy stays in the list even when it cannot be drawn — without it the next save would delete it on the server too
      }
      S.drawings[k].push(d); if (save) saveDraw(); renderObjTree(); return d;
    }
    // A change of the bar type can change the price series (candles ↔ line); drawings on the old one can be neither seen nor chosen → attach them to the present one (D7)
    function moveDraw() {
      Object.keys(CT.TOOLS).forEach(k => S.drawings[k].forEach((d, i) => {
        if (!(d.parts || []).some(x => x.s)) return;
        removeParts(d);
        try { d.parts = CT.TOOLS[k].build(d, gfx(d)); } catch (e) { d.parts = []; }
        const st = CT.styleOf(d); if (Object.keys(st).length) styleObj(k, i, st, false);
      }));
    }
    function restoreDraw(s) { if (!s) return;
      try {
        const items = CT.restoreList(s);
        items.forEach(it => addShape(it.key, it.data, false));
        const seen = {};
        items.forEach(it => { const i = seen[it.key] = (seen[it.key] == null ? 0 : seen[it.key] + 1); if (Object.keys(it.style).length) styleObj(it.key, i, it.style, false); });
      } catch (e) { console.warn('[chart_view] restoring the drawings failed', e); }
    }
    // Queues this symbol's changes. When the window is closed before the save is done, the next visit finds them in '.unsent' and sends them
    const layersNow = () => { try { return (typeof O.layerProvider === 'function' && O.layerProvider()) || {}; } catch (e) { return {}; } };
    const seeUi = () => { S._ui = layersNow().ui || {}; };      // what changes are counted from — settings that came from the saved copy and default indicators are not the user's changes
    seeUi(); S._own = S._ui;      // the user's settings = those of the saved copy + the fields the user changed. A strategy's default indicators are only shown, so they are not in it
    const putUi = ui => { if (drawSync && S.curSym && Object.keys(ui).length) queue({ ui }); };
    function queue(o) {
      const mark = drawKey() + '.unsent';
      const p = queueDraw(drawId(), Object.assign({ url: _syncUrl, ns: NS, key: S.curSym, layers: { ui: S._own }, done: () => LS.set(mark, null) }, o));
      LS.set(mark, JSON.stringify({ ops: p.ops, all: p.all, ui: p.ui, layers: p.layers }));
    }
    function saveDraw(all) {
      const now = serializeDraw(), old = S._drawSeen; S._drawSeen = now;
      if (!drawSync) { LS.set(drawKey(), JSON.stringify(now)); return; }
      if (!S.curSym) { drawSay(tr('What you drew is not saved — the live bars of this symbol have not arrived yet, so it is unknown which symbol it belongs to')); return; }      // saved under the symbol it was drawn on — taking the symbol at sending time (0.8 s later) overwrote the drawings of the one chosen meanwhile
      const ops = all ? {} : CT.diff(old, now), copy = S._drawReady ? now : CT.apply(LS.draw() || old, ops);      // before the server's copy is read the screen is not everything — the browser's copy gets only the changes too
      LS.set(drawKey(), JSON.stringify(copy));
      queue(all ? { all: Date.now(), copy } : { ops, copy });
    }
    function clearDraw(persist) {
      Object.values(S.drawings).forEach(arr => arr.forEach(removeParts));
      S.drawings = CT.empty();
      if (persist) { const blind = !S._drawReady; S._drawN = (S._drawN || 0) + 1; S._drawReady = true; saveDraw(blind); if (drawSync && S.curSym) drawSay(''); }      // clear all = everything that was shown, and when the server's copy was not read yet its older drawings too (so that a late answer does not bring them back, D1b)
      renderObjTree();
      if (O.indEditEl && O.indEditEl.dataset.sel) { O.indEditEl.style.display = 'none'; delete O.indEditEl.dataset.sel; }
    }
    function _lineEndpoints(t1, p1, t2, p2, kind) {
      if (kind !== 'ray' && kind !== 'extended' || timeMode !== 'unix') return [[t1, p1], [t2, p2]];
      const n = S.data.length; if (n < 2) return [[t1, p1], [t2, p2]];
      const tFirst = toNum(S.data[0].time), tLast = toNum(S.data[n - 1].time);
      const a = toNum(t1), b = toNum(t2), slope = (b !== a) ? (p2 - p1) / (b - a) : 0, at = t => p1 + slope * (toNum(t) - a);
      if (kind === 'ray') { const to = (b >= a) ? tLast : tFirst; return [[t1, p1], [to, at(to)]]; }
      return [[tFirst, at(tFirst)], [tLast, at(tLast)]];
    }
    function askText(cb) {
      const e = O.indEditEl; if (!e) { const v = prompt(tr('Text label')); cb(v || null); return; }
      e.innerHTML = '<h4>' + _esc(tr('Text label')) + '</h4><input id="_txtIn" style="width:190px;background:#2a2e39;color:#d1d4dc;border:1px solid #363a45;border-radius:4px;padding:4px 6px"> <div class="btns"><button class="tg" id="_txtOk">' + _esc(tr('Confirm')) + '</button></div>';
      e.style.display = 'block';
      const i = e.querySelector('#_txtIn'); i.focus();
      const done = () => { const v = i.value.trim(); e.style.display = 'none'; cb(v || null); };
      e.querySelector('#_txtOk').onclick = done;
      i.onkeydown = ev => { if (ev.key === 'Enter') done(); if (ev.key === 'Escape') { e.style.display = 'none'; cb(null); } };
    }
    function loadDraw() {
      clearDraw(false); shapeDone(); S.measureA = null;      // points begun on the symbol before and an open text box are dropped (the chosen tool stays, D4, D12)
      if (O.indEditEl) O.indEditEl.style.display = 'none';
      const n = S._drawN = (S._drawN || 0) + 1, id = drawId();      // a late answer for the symbol or bar length before is dropped
      S._drawReady = false; S._drawSeen = null;
      if (drawSync) drawSay('');
      if (drawSync && !S.curSym) return;      // bars without a symbol name — what was kept without a name belongs to no known symbol
      if (!drawSync) { restoreDraw(LS.draw()); return; }
      const left = LS.get(drawKey() + '.unsent');
      if (!PEND[id] && left) {      // last time the window was closed before the save was done
        let m = null; try { m = JSON.parse(left); } catch (e) { lost('reading the unsent drawings (the whole copy is sent again)', e); }
        if (m && m.all && !(Date.now() - m.all < 36e5)) { m.all = 0; drawSay(tr('The last \'clear all\' did not reach the server and is more than an hour old, so it is not applied')); }      // it silently deleted what another device had drawn meanwhile (R2-B)
        const copy = LS.draw() || {};
        queue(m && m.ops ? Object.assign(m, Object.keys(m.ops).length || m.all ? { copy } : {}) : { ops: CT.diff(null, copy), copy });
      }
      const kept = (PEND[id] && PEND[id].copy) || LS.draw();
      const show = s => { clearDraw(false); restoreDraw(s); S._drawSeen = serializeDraw(); };
      const mine = s => { const p = PEND[id]; return p ? CT.apply(s, p.ops, p.all) : s; };      // with what was drawn and deleted while reading
      if (PEND[id]) show(mine(kept));      // the copy with the unsent changes — shown while reading too
      readDraw({ url: _syncUrl, ns: NS, key: S.curSym }).then(s => {
        if (n !== S._drawN) return;
        const d = drawOf(s), p = PEND[id];
        show(mine(CT.hasAny(d) ? d : kept)); S._drawReady = true;
        const layers = uiOn(layersOf(s), p);
        if (typeof O.onLayers === 'function' && layers) { S._own = uiPut(S._own, layers.ui || {}); O.onLayers(layers); seeUi(); }
      }).catch(e => {
        if (n !== S._drawN) return;
        show(mine(kept));
        drawSay([tr('The saved drawings could not be read — {why}', { why: e.message }), CT.hasAny(kept) ? tr('this browser\'s copy is shown') : '', tr('choose the symbol again to read them again')].filter(Boolean).join(' · '));
      });
    }
    // preview (trend, Fibonacci, channel) — against freezes: no autoscale, one draw per frame
    let drawPreview = null, _prevRAF = null, _prevPend = null;
    function clearPreview() { if (_prevRAF) { cancelAnimationFrame(_prevRAF); _prevRAF = null; } _prevPend = null; if (drawPreview) { rmSeries(drawPreview); drawPreview = null; } }
    function updatePreview(t2, p2) {
      if (!S.drawTmp) return; _prevPend = { t2, p2 }; if (_prevRAF) return;
      _prevRAF = requestAnimationFrame(() => { _prevRAF = null; const d = _prevPend; if (!d || !S.drawTmp) return;
        if (!drawPreview) drawPreview = addLine({ color: '#ffeb3b', lineWidth: 1, lineStyle: 2, priceLineVisible: false, lastValueVisible: false, crosshairMarkerVisible: false, autoscaleInfoProvider: () => null });
        const a = toNum(S.drawTmp.t) <= toNum(d.t2) ? [{ time: S.drawTmp.t, value: S.drawTmp.p }, { time: d.t2, value: d.p2 }] : [{ time: d.t2, value: d.p2 }, { time: S.drawTmp.t, value: S.drawTmp.p }];
        try { drawPreview.setData(a); } catch (e) { lost('preview', e); } });
    }
    let chPrev1 = null, chPrev2 = null, _chRAF = null, _chPend = null;
    function clearChPreview() { if (_chRAF) { cancelAnimationFrame(_chRAF); _chRAF = null; } _chPend = null; [chPrev1, chPrev2].forEach(s => { if (s) rmSeries(s); }); chPrev1 = chPrev2 = null; }
    function _chSeries() { return addLine({ color: '#42a5f5', lineWidth: 1, lineStyle: 2, priceLineVisible: false, lastValueVisible: false, crosshairMarkerVisible: false, autoscaleInfoProvider: () => null }); }
    function updateChPreview(t, p) {
      if (!S.drawTmp) return; _chPend = { t, p }; if (_chRAF) return;
      _chRAF = requestAnimationFrame(() => { _chRAF = null; const d = _chPend; if (!d || !S.drawTmp) return;
        if (!S.drawTmp2) { if (!chPrev1) chPrev1 = _chSeries();
          const a = toNum(S.drawTmp.t) <= toNum(d.t) ? [{ time: S.drawTmp.t, value: S.drawTmp.p }, { time: d.t, value: d.p }] : [{ time: d.t, value: d.p }, { time: S.drawTmp.t, value: S.drawTmp.p }];
          try { chPrev1.setData(a); } catch (e) { lost('preview', e); } }
        else { const aa = toNum(S.drawTmp.t), bb = toNum(S.drawTmp2.t), slope = (bb !== aa) ? (S.drawTmp2.p - S.drawTmp.p) / (bb - aa) : 0;
          const off = d.p - (S.drawTmp.p + slope * (toNum(d.t) - aa));
          const e = _lineEndpoints(S.drawTmp.t, S.drawTmp.p, S.drawTmp2.t, S.drawTmp2.p, timeMode === 'unix' ? 'extended' : 'trend');
          if (!chPrev1) chPrev1 = _chSeries(); if (!chPrev2) chPrev2 = _chSeries();
          try { chPrev1.setData([{ time: e[0][0], value: e[0][1] }, { time: e[1][0], value: e[1][1] }]); } catch (_e) { lost('preview', _e); }
          try { chPrev2.setData([{ time: e[0][0], value: e[0][1] + off }, { time: e[1][0], value: e[1][1] + off }]); } catch (_e) { lost('preview', _e); } } });
    }
    function findNearest(x, y) {
      const ts = S.cPrice.timeScale(), sc = priceSer(), TH = 12; let best = null, bestD = TH;
      const P = { x: t => ts.timeToCoordinate(t), y: p => sc.priceToCoordinate(p) };
      Object.keys(CT.TOOLS).forEach(k => S.drawings[k].forEach((d, i) => {
        let dd = null; try { dd = CT.TOOLS[k].hit(d, P, x, y); } catch (e) { lost('choosing a drawing', e); }
        if (dd != null && dd < bestD) { bestD = dd; best = { k, i }; }
      }));
      return best;
    }
    function deleteNearest(x, y) { const b = findNearest(x, y); if (!b) return false; objDelete(b.k, b.i); return true; }
    // ── editing a drawing (11-26, asked by the user): colour, width and label change in place (not made anew, so order and position stay) ──
    const PALETTE = ['#ffeb3b', '#ef5350', '#26a69a', '#2962ff', '#ab47bc', '#ffffff'];
    function styleObj(k, i, st, save) {
      const d = S.drawings[k][i]; if (!d) return; Object.assign(d, st);
      const lo = Object.assign({}, d.color ? { color: d.color } : {}, d.w ? { lineWidth: d.w } : {});
      try {
        d.parts.forEach(x => { if (x.kind === 'pl' || x.kind === 'ser') x.h.applyOptions(lo); });
        if (CT.TOOLS[k].restyle) CT.TOOLS[k].restyle(d, d.parts);
        d.parts.forEach(x => { if (x.kind === 'prim' && x.h._ru) x.h._ru(); });
      } catch (e) { lost('changing the look of a drawing', e); }
      if (save) { saveDraw(); renderObjTree(); }
    }
    function selectAt(x, y) {
      const e = O.indEditEl, b = findNearest(x, y); if (!e) return false;
      if (!b) { if (e.dataset.sel) { e.style.display = 'none'; delete e.dataset.sel; } return false; }
      const T = CT.TOOLS[b.k], d = S.drawings[b.k][b.i], lbl = !!T.label;
      const cur = d.label || (T.labelOf ? T.labelOf(d) : '') || '';
      e.innerHTML = '<h4>' + _esc(tr('Edit drawing')) + '</h4><div class="prow" id="_deC">' + PALETTE.map(c => `<span data-dec="${c}" style="display:inline-block;width:18px;height:18px;border-radius:4px;cursor:pointer;background:${c};outline:${(d.color || '') === c ? '2px solid #d1d4dc' : 'none'}"></span>`).join('') + '</div>'
        + '<div class="prow"><label>' + _esc(tr('Line width')) + '</label><span>' + [1, 2, 3, 4].map(w => `<button class="tg" data-dew="${w}" style="${(d.w || 0) === w ? 'background:#2962ff' : ''}">${w}</button>`).join(' ') + '</span></div>'
        + (lbl ? `<div class="prow"><label>${_esc(tr('Label'))}</label><input id="_deL" value="${_esc(cur)}"></div>` : '')
        + '<div class="btns"><button class="tg" data-ded="1">' + _esc(tr('Delete')) + '</button><button class="tg" data-dex="1">' + _esc(tr('Close')) + '</button></div>';
      e.dataset.sel = b.k + ':' + b.i;
      const r = priceEl.getBoundingClientRect(); e.style.left = Math.min(r.left + x + 12, window.innerWidth - 300) + 'px'; e.style.top = Math.min(r.top + y + 12, window.innerHeight - 200) + 'px';
      e.style.display = 'block';
      e.onclick = ev => { const t = ev.target; ev.stopPropagation();   // redrawing takes t out of the DOM, and the host would close the box as a click outside
        if (t.dataset.dec) { styleObj(b.k, b.i, { color: t.dataset.dec }, true); selectAt(x, y); }
        else if (t.dataset.dew) { styleObj(b.k, b.i, { w: +t.dataset.dew }, true); selectAt(x, y); }
        else if (t.dataset.ded) { e.style.display = 'none'; delete e.dataset.sel; objDelete(b.k, b.i); }
        else if (t.dataset.dex) { e.style.display = 'none'; delete e.dataset.sel; } };
      const L = e.querySelector('#_deL');
      if (L) L.onkeydown = ev => { if (ev.key === 'Enter') { const v = L.value.trim(); if (T.labelRequired && !v) return; styleObj(b.k, b.i, { label: v }, true); e.style.display = 'none'; delete e.dataset.sel; } };
      return true;
    }
    function objDelete(k, i) {
      const d = S.drawings[k] && S.drawings[k][i]; if (!d) return;
      removeParts(d);
      S.drawings[k].splice(i, 1); saveDraw(); renderObjTree();
      if (O.indEditEl && O.indEditEl.dataset.sel) { O.indEditEl.style.display = 'none'; delete O.indEditEl.dataset.sel; }   // the indexes shift, so an open edit box is closed
    }
    function renderObjTree() {
      if (!objtreeEl) return; const rows = [];
      Object.keys(CT.TOOLS).forEach(k => S.drawings[k].forEach((d, i) => rows.push(
        `<div class="otrow"><span class="oth">${_esc(CT.TOOLS[k].name(d, i))}</span><span class="otx" data-otk="${k}" data-oti="${i}" title="${_esc(tr('Delete'))}">✕</span></div>`)));
      if (!rows.length) { objtreeEl.style.display = 'none'; objtreeEl.innerHTML = ''; return; }
      objtreeEl.style.display = 'block'; objtreeEl.innerHTML = `<div class="othd">${_esc(tr('Drawings'))} (${rows.length})</div>` + rows.join('');
    }

    // ── indicators: the server's registry is the only source ──
    const xrOn = () => S.ind.xr.show && S.curItv === '2h' && /^(BTC|ETH|SOL)USDT/.test(S.curSym);      // the expected range only where it was measured (M99)
    function _serverSpecs() {
      const I = S.ind, s = [];
      if (I.ma1.show) s.push({ id: 'ma1', type: 'ma', params: { period: I.ma1.period, ma_type: I.ma1.ma_type } });
      if (I.ma2.show) s.push({ id: 'ma2', type: 'ma', params: { period: I.ma2.period, ma_type: I.ma2.ma_type } });
      if (I.ema.show) s.push({ id: 'ema', type: 'ma', params: { period: I.ema.period, ma_type: 'EMA' } });
      if (I.bb.show) s.push({ id: 'bb', type: 'bb', params: { period: I.bb.period, std: I.bb.std } });
      if (I.dc.show) s.push({ id: 'dc', type: 'dc', params: { period: I.dc.period } });
      if (I.sar.show) s.push({ id: 'sar', type: 'psar', params: { start: I.sar.start, inc: I.sar.inc, max: I.sar.max } });
      if (I.vwap.show) s.push({ id: 'vwap', type: 'vwap', params: { period: I.vwap.period } });
      if (I.st.show) s.push({ id: 'st', type: 'supertrend', params: { period: I.st.period, multiplier: I.st.multiplier } });
      if (I.adx.show) s.push({ id: 'adx', type: 'adx', params: { period: I.adx.period } });
      if (I.macd.show) s.push({ id: 'macd', type: 'macd', params: { fast: I.macd.fast, slow: I.macd.slow, signal: I.macd.signal } });
      if (I.rsi.show) s.push({ id: 'rsi', type: 'rsi', params: { period: I.rsi.period } });
      if (I.stoch.show) s.push({ id: 'stoch', type: 'stoch', params: { k: I.stoch.k, smooth: I.stoch.smooth, d: I.stoch.d } });
      if (I.atr.show) s.push({ id: 'atr', type: 'atr', params: { period: I.atr.period } });
      if (I.obv.show) s.push({ id: 'obv', type: 'obv', params: {} });
      if (I.cci.show) s.push({ id: 'cci', type: 'cci', params: { period: I.cci.period } });
      if (I.willr.show) s.push({ id: 'willr', type: 'willr', params: { period: I.willr.period } });
      if (I.mfi.show) s.push({ id: 'mfi', type: 'mfi', params: { period: I.mfi.period } });
      if (xrOn()) s.push({ id: 'xr', type: 'xrange', params: {} });
      return s;
    }
    function _recomputeIndicators() {
      const o = S.data, specs = _serverSpecs();
      if (S._indOf !== S.lastKey) {      // lines of the symbol before are emptied without waiting for the answer — when it failed or never came they stayed over the new symbol's bars
        S._indOf = S.lastKey; [S.ov, ...Object.values(S.osc).map(x => x.s)].flatMap(x => Object.values(x)).forEach(s => s.setData([])); indErr([]);
      }
      if (!o.length || !specs.length) { S._indOk = ++S._indSeq; indErr([]); return; }      // a late answer for the bars before is dropped even when there is nothing left to ask — with only the expected range on, a change of the bar length drew old values over the new bars (Neon 12-25 no. 4)
      const fp = o.length + '|' + o.at(-1).time + '|' + o.at(-1).c + '|' + S.lastKey + '|' + JSON.stringify(specs);
      if (fp === S._indFp) return;
      const seq = ++S._indSeq, key = S.lastKey;
      const bad = m => { if (key === S.lastKey && seq > S._indOk) indErr([['', m]]); };      // a newer question may be out already: as long as none after this one succeeded, the failure is said
      const candles = o.map(x => ({ t: x.time, o: x.o, h: x.h, l: x.l, c: x.c, v: x.v }));
      fetch(computeUrl, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ candles, indicators: specs }), signal: AbortSignal.timeout(20000) })
        .then(r => r.json()).then(d => {
          if (d.error || !d.results) { bad(d.error || tr('unknown answer')); return; }
          if (seq !== S._indSeq) return;
          const fail = _applyServerInd(d.results); S._indFp = fp; S._indOk = seq;      // 'done' only after everything is drawn — set earlier, bad would keep quiet about a failure while drawing
          indErr(specs.map(x => [x.id, !d.results[x.id] ? tr('not in the answer') : d.results[x.id].error]).filter(x => x[1]).concat(fail ? [['', tr('drawing failed — {why}', { why: fail.message })]] : []));
        }).catch(e => bad(e.message));
    }
    function _applyServerInd(R) {
      const g = (id, k) => { const r = R[id]; return (r && r.series && r.series[k]) || null; };
      let fail = null;
      const set = (series, arr) => { try { series.setData(arr ? ld(arr) : []); } catch (e) { fail = fail || e; } };      // one that cannot be drawn does not stop the others; it is said at the end
      const I = S.ind, t = S.times;
      if (I.ma1.show) { S.ov.ma1.applyOptions({ color: I.ma1.color }); set(S.ov.ma1, g('ma1', 'value')); }
      if (I.ma2.show) { S.ov.ma2.applyOptions({ color: I.ma2.color }); set(S.ov.ma2, g('ma2', 'value')); }
      if (I.ema.show) { S.ov.ema.applyOptions({ color: I.ema.color }); set(S.ov.ema, g('ema', 'value')); }
      if (I.bb.show) { set(S.ov.bbu, g('bb', 'upper')); set(S.ov.bbl, g('bb', 'lower')); }
      if (I.dc.show) { set(S.ov.dcu, g('dc', 'upper')); set(S.ov.dcl, g('dc', 'lower')); }
      if (I.sar.show) set(S.ov.sar, g('sar', 'value'));
      if (I.vwap.show) set(S.ov.vwap, g('vwap', 'value'));
      if (I.st.show) set(S.ov.st, g('st', 'value'));
      const _osc = (k, data, fill) => { if (I[k].show && data) { const Q = ensureOsc(k); if (Q) fill(Q.s); } else dropOsc(k); };
      _osc('adx', g('adx', 'adx'), Ss => { set(Ss.adx, g('adx', 'adx')); set(Ss.p, g('adx', 'pdi')); set(Ss.n, g('adx', 'ndi')); });
      _osc('macd', g('macd', 'macd'), Ss => { Ss.h.setData(ld(g('macd', 'hist') || []).map(x => x.value == null ? x : ({ time: x.time, value: x.value, color: x.value >= 0 ? 'rgba(38,166,154,0.5)' : 'rgba(239,83,80,0.5)' }))); set(Ss.m, g('macd', 'macd')); set(Ss.s, g('macd', 'signal')); });
      _osc('rsi', g('rsi', 'value'), Ss => { set(Ss.v, g('rsi', 'value')); if (t.length) { Ss.hi.setData([{ time: t[0], value: 70 }, { time: t[t.length - 1], value: 70 }]); Ss.lo.setData([{ time: t[0], value: 30 }, { time: t[t.length - 1], value: 30 }]); } });
      _osc('stoch', g('stoch', 'k'), Ss => { set(Ss.k, g('stoch', 'k')); set(Ss.d, g('stoch', 'd')); });
      _osc('atr', g('atr', 'value'), Ss => set(Ss.v, g('atr', 'value')));
      _osc('obv', g('obv', 'value'), Ss => set(Ss.v, g('obv', 'value')));
      _osc('cci', g('cci', 'value'), Ss => set(Ss.v, g('cci', 'value')));
      _osc('willr', g('willr', 'value'), Ss => set(Ss.v, g('willr', 'value')));
      _osc('mfi', g('mfi', 'value'), Ss => set(Ss.v, g('mfi', 'value')));
      _osc('xr', g('xr', 'fcst'), Ss => { set(Ss.v, g('xr', 'fcst')); set(Ss.r, g('xr', 'real')); });
      return fail;
    }

    // ── drawing the bars ──
    function _recompute() {
      const o = S.data; S.times = o.map(c => c.time);
      const disp = (S.chartType === 'ha') ? heikinAshi(o) : o;
      const cd = disp.map((x, i) => ({ time: S.times[i], open: x.o, high: x.h, low: x.l, close: x.c }));
      if (S.chartType === 'line') { S.sLine.setData(o.map((x, i) => ({ time: S.times[i], value: x.c }))); S.sCandle.setData([]); }
      else { S.sCandle.setData(cd); S.sLine.setData([]); }
      S.lastCandle = o.length ? { open: o.at(-1).o, high: o.at(-1).h, low: o.at(-1).l, close: o.at(-1).c } : null;
      S.sVol.setData(S.volShow ? o.map((x, i) => ({ time: S.times[i], value: x.v, color: x.c >= x.o ? 'rgba(38,166,154,0.45)' : 'rgba(239,83,80,0.45)' })) : []);
      const I = S.ind;
      // skipInd = no indicators over a very long series (the bars of a whole backtest) — setData would freeze the page
      if (S.skipInd) {
        [S.ov.ma1, S.ov.ma2, S.ov.ema, S.ov.bbu, S.ov.bbl, S.ov.dcu, S.ov.dcl, S.ov.sar, S.ov.vwap, S.ov.st].forEach(s => { s.setData([]); });
        OSCS.forEach(dropOsc); S._indOk = ++S._indSeq; indErr([]); return;
      }
      if (!I.ma1.show) S.ov.ma1.setData([]);
      if (!I.ma2.show) S.ov.ma2.setData([]);
      if (!I.ema.show) S.ov.ema.setData([]);
      if (!I.bb.show) { S.ov.bbu.setData([]); S.ov.bbl.setData([]); }
      if (!I.dc.show) { S.ov.dcu.setData([]); S.ov.dcl.setData([]); }
      if (!I.sar.show) S.ov.sar.setData([]);
      if (!I.vwap.show) S.ov.vwap.setData([]);
      if (!I.st.show) S.ov.st.setData([]);
      OSCS.forEach(k => { if (!I[k].show || (k === 'xr' && !xrOn())) dropOsc(k); });
      _recomputeIndicators();
    }
    const ohlc = x => (x ? { open: x.o, high: x.h, low: x.l, close: x.c } : null);
    const restBar = () => ohlc(S.data[S.legendAt]) || S.lastCandle;      // the legend's bar without a crosshair = the replay cursor's bar, else the last one
    function renderLegend(c) {
      if (O.onLegend) { O.onLegend(c); return; }
      if (!legendEl) return; if (!c) { legendEl.innerHTML = ''; return; }
      const cls = c.close >= c.open ? 'g' : 'r', ch = (c.close / c.open - 1) * 100;
      legendEl.innerHTML = `<span class="ttl">${S.curSym} · ${S.curItv}</span>　<span class="${cls}">${CT.pct(ch)}</span><br>O <span class="${cls}">${CT.px(c.open)}</span>　H <span class="${cls}">${CT.px(c.high)}</span>　L <span class="${cls}">${CT.px(c.low)}</span>　C <span class="${cls}">${CT.px(c.close)}</span>`;
    }
    function applyLog() { try { S.cPrice.priceScale('right').applyOptions({ mode: S.logScale ? LC.PriceScaleMode.Logarithmic : LC.PriceScaleMode.Normal }); } catch (e) { lost('log scale', e); } }

    // ── set-up ──
    function initSingle() {
      const tt = timeText(() => S.dateOnly);
      S.cPrice = LC.createChart(priceEl, {
        layout: { background: { type: 'solid', color: '#131722' }, textColor: '#d1d4dc', fontSize: 11, panes: { separatorColor: '#2a2e39', separatorHoverColor: 'rgba(41,98,255,0.35)', enableResize: true } },
        grid: { vertLines: { color: '#1e222d' }, horzLines: { color: '#1e222d' } },
        crosshair: { mode: LC.CrosshairMode.Normal },
        rightPriceScale: { borderColor: '#2a2e39', scaleMargins: { top: 0.06, bottom: 0.22 } },
        timeScale: { borderColor: '#2a2e39', timeVisible: timeMode === 'unix', secondsVisible: false, ...(timeMode === 'unix' ? { tickMarkFormatter: tt.tick } : {}) },
        ...(timeMode === 'unix' ? { localization: { timeFormatter: tt.cross } } : {}),
        autoSize: true,
      });
      S.sCandle = addCandle({ upColor: '#26a69a', downColor: '#ef5350', borderVisible: false, wickUpColor: '#26a69a', wickDownColor: '#ef5350' });
      S.sLine = addLine({ color: '#58a6ff', lineWidth: 2, priceLineVisible: false, lastValueVisible: false });
      S.sVol = addHist({ priceFormat: { type: 'volume' }, priceScaleId: 'v' });
      S.cPrice.priceScale('v').applyOptions({ scaleMargins: { top: 0.82, bottom: 0 } });
      const OV = o => addLine(Object.assign({ priceLineVisible: false, lastValueVisible: false }, o));
      S.ov.ma1 = OV({ color: S.ind.ma1.color, lineWidth: 2 });
      S.ov.ma2 = OV({ color: S.ind.ma2.color, lineWidth: 2 });
      S.ov.ema = OV({ color: S.ind.ema.color, lineWidth: 2 });
      S.ov.bbu = OV({ color: 'rgba(120,123,134,0.6)', lineWidth: 1 });
      S.ov.bbl = OV({ color: 'rgba(120,123,134,0.6)', lineWidth: 1 });
      S.ov.dcu = OV({ color: 'rgba(41,98,255,0.45)', lineWidth: 1, lineStyle: 2 });
      S.ov.dcl = OV({ color: 'rgba(239,83,80,0.45)', lineWidth: 1, lineStyle: 2 });
      S.ov.sar = OV({ color: '#b2b5be', lineWidth: 1, pointMarkersVisible: true, pointMarkersRadius: 1.6, crosshairMarkerVisible: false });
      S.ov.vwap = OV({ color: '#e040fb', lineWidth: 2 });
      S.ov.st = OV({ color: '#00bcd4', lineWidth: 2 });

      // a point of a line chart has a close only and the legend read 'NaN%' → the bar of that time is looked up in the data
      S.cPrice.subscribeCrosshairMove(p => { const c = p.seriesData && p.seriesData.get(priceSer()); renderLegend(!c ? restBar() : c.open == null ? ohlc(S.data.find(x => x.time === p.time)) || restBar() : c); });
      S.cPrice.subscribeCrosshairMove(p => { if (p.paneIndex) return; if (!S.drawTmp || !p.point || p.time === undefined) return; const pr = priceSer().coordinateToPrice(p.point.y); if (pr == null) return; const pv = (curTool() || {}).preview; if (pv === 'line') updatePreview(p.time, pr); else if (pv === 'channel') updateChPreview(p.time, pr); });
      S.cPrice.subscribeClick(onClick);
      // two quick clicks come from the library as one double click — that lost the second point of a drawing (11-26)
      if (S.cPrice.subscribeDblClick) S.cPrice.subscribeDblClick(onClick);
      priceEl.addEventListener('contextmenu', e => { if (S.drawMode && S.drawTmp) { shapeDone(); setDrawMode(null); e.preventDefault(); return; } const r = priceEl.getBoundingClientRect(); if (deleteNearest(e.clientX - r.left, e.clientY - r.top)) e.preventDefault(); });
      if (objtreeEl) objtreeEl.addEventListener('click', e => { const x = e.target.closest('.otx'); if (x) objDelete(x.dataset.otk, +x.dataset.oti); });
      applyLog();
    }
    function onClick(p) {
      if (p.paneIndex) return;
      // measure: % and number of bars between two points
      if (S.drawMode === 'measure') {
        if (!p.point || p.time === undefined) return; const price = priceSer().coordinateToPrice(p.point.y); if (price == null) return;
        if (!S.measureA) { S.measureA = { t: p.time, p: price }; if (O.measureEl) O.measureEl.textContent = tr('Measure: click the second point…'); }
        else { const pct = (price / S.measureA.p - 1) * 100; let bars = 0;
          const a = toNum(S.measureA.t), b = toNum(p.time); bars = S.data.filter(c => { const tn = toNum(c.time); return (tn >= a && tn <= b) || (tn >= b && tn <= a); }).length;
          if (O.measureEl) O.measureEl.textContent = tr('Measure Δ {pct} · {n} bars · {from}→{to}', { pct: CT.pct(pct), n: bars, from: CT.px(S.measureA.p), to: CT.px(price) });
          S.measureA = null; }
        return;
      }
      if (!S.drawMode) { if (p.point) selectAt(p.point.x, p.point.y); return; }
      if (!p.point || p.time === undefined) return;
      const price = priceSer().coordinateToPrice(p.point.y); if (price == null) return;
      // 'alert' is no drawing — handed to the host (price alerts), then the mode ends
      if (S.drawMode === 'alert') { if (O.onAlert) O.onAlert(price); setDrawMode(null); return; }
      const mode = CT.MODES[S.drawMode], T = mode && CT.TOOLS[mode.tool]; if (!T) return;
      S.drawPts.push({ t: p.time, p: price });
      if (S.drawPts.length === 1) S.drawTmp = S.drawPts[0]; else if (S.drawPts.length === 2) S.drawTmp2 = S.drawPts[1];   // the points the preview reads
      if (S.drawPts.length < T.pts) return;
      const pts = S.drawPts.slice();
      const n = S._drawN;
      if (T.ask === 'text') askText(txt => { if (txt && n === S._drawN) addShape(mode.tool, T.from(pts, Object.assign({}, mode, { text: txt })), true); shapeDone(); });
      else { addShape(mode.tool, T.from(pts, mode), true); shapeDone(); }
    }
    // the tool stays chosen after a drawing is finished (11-26, the user: 'until pressed again'), only the points are cleared. Off = the same button again, Esc, right click
    function shapeDone() { S.drawTmp = null; S.drawTmp2 = null; S.drawPts = []; clearPreview(); clearChPreview(); }
    function curTool() { const m = CT.MODES[S.drawMode]; return m && CT.TOOLS[m.tool]; }
    function setDrawMode(m) {
      S.drawMode = (S.drawMode === m) ? null : m; S.drawTmp = null; S.drawTmp2 = null; S.drawPts = []; S.measureA = null;
      clearPreview(); clearChPreview();
      priceEl.style.cursor = S.drawMode ? 'crosshair' : '';
      if (O.onDrawMode) O.onDrawMode(S.drawMode);
    }

    initSingle();

    // ── what the host can call ──
    return {
      // candles: [{time,o,h,l,c,v}] (time as the library takes it) or [{t,o,h,l,c,v}] (t = ISO time or date, converted by timeMode)
      // meta: {isNew, symbol, interval, dateOnly, preserveZoom, zoomShift, skipIndicators} — dateOnly = these bars have no time of day (daily, weekly, monthly stock bars)
      setData(candles, meta) {
        meta = meta || {};
        const sym = meta.symbol || '', itv = meta.interval || '';
        const key = sym + '|' + itv;
        const isNew = ('isNew' in meta) ? meta.isNew : (key !== S.lastKey), symNew = sym !== S.curSym;
        S.data = (candles || []).map(x => {
          const tm = ('time' in x) ? x.time : (timeMode === 'unix' ? toNum(x.t) : x.t);
          return { time: tm, o: x.o, h: x.h, l: x.l, c: x.c, v: x.v };
        });
        S.lastKey = key; S.curSym = sym; S.curItv = itv; S._indFp = ''; S.dateOnly = !!meta.dateOnly;
        if (S.data.length) [S.sCandle, S.sLine].forEach(s => fitPrice(s, S.data[S.data.length - 1].c));
        S.skipInd = !!meta.skipIndicators;
        let sv = null;
        if (!isNew && meta.preserveZoom) { try { sv = S.cPrice.timeScale().getVisibleLogicalRange(); } catch (e) { lost('keeping the place on the axis', e); } }
        _recompute();
        if (isNew) { try { S.cPrice.timeScale().fitContent(); } catch (e) { lost('fitting the axis', e); } loadDraw(); }
        else if (symNew) loadDraw();      // a new symbol whose backtest bars came before its live bars — the drawings of the one before must not stay
        else if (sv) { const sh = meta.zoomShift || 0; try { S.cPrice.timeScale().setVisibleLogicalRange({ from: sv.from + sh, to: sv.to + sh }); } catch (e) { lost('keeping the place on the axis', e); } }
        renderLegend(restBar());
      },
      // the last bar made from trades — into the data (S.data) as well: only on the screen it vanished when the bar type or an indicator changed (batch 12 review P-3)
      tick(b) {
        const o = S.data, last = o[o.length - 1]; if (last && b.time < last.time) return;
        if (last && b.time === last.time) o[o.length - 1] = b; else { o.push(b); S.times.push(b.time); }
        const x = S.chartType === 'ha' ? heikinAshi(o)[o.length - 1] : b;
        priceSer().update(S.chartType === 'line' ? { time: b.time, value: b.c } : { time: b.time, open: x.o, high: x.h, low: x.l, close: x.c });
        if (S.volShow) S.sVol.update({ time: b.time, value: b.v, color: b.c >= b.o ? 'rgba(38,166,154,0.45)' : 'rgba(239,83,80,0.45)' });
        S.lastCandle = ohlc(b);
      },
      setLegendBar(i) { S.legendAt = i; renderLegend(restBar()); },      // bar of the replay cursor (null = the last bar)
      setShow(key, on) { if (S.ind[key]) { S.ind[key].show = !!on; S._indFp = ''; _recompute(); } },
      setParam(key, field, val) { if (S.ind[key] && field in S.ind[key]) { S.ind[key][field] = val; S._indFp = ''; _recompute(); } },
      setColor(key, color) { if (S.ind[key]) { S.ind[key].color = color; S._indFp = ''; _recompute(); } },
      // many indicator settings at once; volOn switches the volume too
      setIndConfig(indPartial, volOn) {
        Object.keys(indPartial || {}).forEach(k => { if (S.ind[k]) Object.assign(S.ind[k], indPartial[k]); });
        if (volOn !== undefined) S.volShow = !!volOn;
        S._indFp = ''; _recompute();
      },
      setShowVolume(on) { S.volShow = !!on; _recompute(); },
      setChartType(t) { const a = marks(), s0 = priceSer(); S.chartType = t; _recompute(); putMarks(a); if (priceSer() !== s0) moveDraw(); },
      // Screen settings live in the same saved copy as the drawings — changing only a setting was undone by the next read (D9). Only the changed fields are sent, the drawings are not touched. seen = not changed by the user (saved copy, default indicators) → only the base moves
      saveLayers(seen, whole, wait) {      // whole = the user chose a preset: fields that already looked like that count as chosen. wait = waiting for a new symbol's bars — not saved to the symbol before, but remembered as the user's
        const now = layersNow().ui || {}, ui = uiDiff(S._ui, now); seeUi(); if (seen) return;
        if (whole) ui.show = now.show;
        S._own = uiPut(S._own, ui); if (!wait) putUi(ui);
      },
      setLog(on) { S.logScale = !!on; applyLog(); },
      setDrawMode, clearDraw: () => clearDraw(true),
      reloadDrawings: () => loadDraw(),
      redraw: () => _recompute(),
      getInd: () => S.ind,
      chart: () => S.cPrice,
      priceSeries: () => priceSer(),
      candleSeries: () => S.cPrice,   // returns the chart; the series itself = priceSeries
      addLine: opts => addLine(opts),   // for the compare and balance lines
      removeSeries: rmSeries,
      setMarkers: putMarks,
      markers: marks,   // the markers now on the canvas, where they cannot be read as text
      priceScale: id => S.cPrice.priceScale(id),
    };
  }

  // ── helpers for the other charts (split view, magnifier): the same look ──
  function mkChart(el, opts) {      // opts.dateOnly = dates only (daily, weekly, monthly stock bars)
    const { dateOnly, timeScale, ...rest } = opts || {}, tt = timeText(() => !!dateOnly);
    return LC.createChart(el, Object.assign({
      layout: { background: { type: 'solid', color: '#131722' }, textColor: '#d1d4dc', fontSize: 11, panes: { separatorColor: '#2a2e39', separatorHoverColor: 'rgba(41,98,255,0.35)', enableResize: true } },
      grid: { vertLines: { color: '#1e222d' }, horzLines: { color: '#1e222d' } },
      crosshair: { mode: LC.CrosshairMode.Normal },
      rightPriceScale: { borderColor: '#2a2e39' },
      timeScale: { borderColor: '#2a2e39', timeVisible: true, secondsVisible: false, tickMarkFormatter: tt.tick, ...timeScale },
      localization: { timeFormatter: tt.cross },
      autoSize: true,
    }, rest));
  }
  let _syncing = false;
  function sync(list) {
    list.forEach(src => src.timeScale().subscribeVisibleLogicalRangeChange(r => {
      if (_syncing || !r) return; _syncing = true;
      list.forEach(d => { if (d !== src) d.timeScale().setVisibleLogicalRange(r); }); _syncing = false;
    }));
  }
  function toTs(s) {
    if (typeof s === 'number') return s;
    const t = '' + s;
    return Math.floor(new Date(t.endsWith('Z') ? t : t + 'Z').getTime() / 1000);
  }

  window.ChartView = {
    create, LC, mkChart, sync, toTs, setMarkers, fitPrice,
    addCandle: (ch, o, p) => ch.addSeries(LC.CandlestickSeries, o || {}, p),
    addHist: (ch, o, p) => ch.addSeries(LC.HistogramSeries, o || {}, p),
    addArea: (ch, o, p) => ch.addSeries(LC.AreaSeries, o || {}, p),
    addLine: (ch, o, p) => ch.addSeries(LC.LineSeries, o || {}, p),
  };
})();
