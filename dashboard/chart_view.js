/* chart_view.js — 코인·주식 공통 차트 뷰 모듈 (2026-07-03)
 *
 * 목적: 코인 tv_live 차트의 v5.2 뷰 코어(멀티팬·서버 registry 지표·드로잉)를 자산무관
 *       공통 모듈로 추출. 주식(:8050)이 먼저 채택(plan B) → 코인은 검증 후 이관.
 *
 * 역할(이 모듈이 소유): 단일 LWC v5 멀티팬 차트 · 캔들/라인/하이킨아시 · 볼륨 ·
 *   로그스케일 · 서버 drift-0 registry 지표 소비(오버레이 + 오실레이터 lazy 팬) ·
 *   드로잉(수평/추세/피보/평행채널/박스/텍스트/측정자 + 오브젝트트리 + 미리보기 +
 *   최근접삭제 + 심볼별 localStorage 영속) · 레전드/크로스헤어.
 *
 * 역할 아님(호스트가 담당): 데이터 fetch · 심볼/거래소 선택 · 전략/봇 오버레이 ·
 *   가격알림 · 과거봉 lazy-load · 리플레이 · 코인 split/funding 뷰.
 *
 * 인터페이스(입력/출력):
 *   const view = ChartView.create({
 *     priceEl,                     // 필수: 차트 컨테이너 DOM
 *     legendEl, objtreeEl, indEditEl,   // 선택: 부속 DOM
 *     computeUrl='/api/indicators/compute',       // 서버 registry 지표 엔드포인트(코인 계약)
 *     drawSync=false, drawUrl='/api/tv/drawings', // 선택: 그림 서버 저장(끄면 localStorage 만)
 *     persistNs='chart',           // localStorage 네임스페이스
 *     timeMode='unix',             // 'unix'(코인 연속축) | 'date'('YYYY-MM-DD' 세션갭 collapse)
 *     onIndErr([[지표, 까닭], …]){}             // 선택: 서버 계산이 실패한 지표(빈 목록 = 다 됨, 지표 '' = 전부)
 *     onLegend(candle){}           // 선택: 레전드 커스텀 훅(없으면 내장 레전드)
 *   });
 *   view.setData(candles, {isNew, symbol, interval});  // candles=[{time,o,h,l,c,v}] time=LWC-ready
 *   view.setShow(key,on) · view.setParam(key,field,val) · view.setColor(key,color)
 *   view.setChartType('candle'|'line'|'ha') · view.setLog(on)
 *   view.setDrawMode(<chart_tools.js MODES 키>|'measure'|'alert'|null) · view.clearDraw()   — 그리기 도구 = chart_tools.js 등록표
 *   view.chart() // 하위 LWC chart(호스트가 자산곡선 등 sync에 활용)
 *
 * 지표 키(전 superset — 호스트가 노출 subset만 토글):
 *   오버레이: ma1 ma2 ema bb dc sar vwap st   오실레이터(lazy팬): rsi macd adx stoch atr obv cci willr mfi xr
 */
(function () {
  const LC = window.LightweightCharts;
  if (!LC) { console.error('[chart_view] LightweightCharts(v5) 미로드'); return; }
  const CT = window.ChartTools;      // 그리기 도구 등록표(dashboard/chart_tools.js — /chart_view.js 주소가 앞에 붙여 보낸다)
  if (!CT) { console.error('[chart_view] ChartTools(chart_tools.js) 미로드'); return; }
  const said = new Set(), lost = (what, e) => { if (!said.has(what)) { said.add(what); console.warn('[chart_view] ' + what + ' 실패', e); } };      // 그림 한 조각의 실패 — 차트는 계속, 종류마다 한 번만(매 프레임 부르는 자리가 있다)

  // ── 그림 저장: 서버가 아직 '받았다'고 하지 않은 '변경' — 종목마다 하나. 화면을 떠나도 남고, 저장에 성공했을 때만 지운다 ──
  // 화면의 목록을 통째로 보내지 않는다: 보내기 직전에 서버본을 읽어 이 화면이 한 일(ops = 더함·지움, all = 모두 지움을 누른 시각, ui = 바꾼 화면 설정의 그 칸)만 입혀 쓴다.
  // 통째로 보내던 때는 다른 창이 그린 것을 지우고(S-A), 지운 것을 되살리고(S-B·S-D), 못 읽은 옛 그림을 지웠다(D1) — 같은 뿌리.
  // 설정을 통째로 보내던 때는 저장본을 못 읽은 종목에서 봉 종류 하나만 바꿔도 앞 종목의 지표 전체가 이 종목을 덮었다(R2-A)
  // shortcut: 읽기 시작부터 쓰기까지(보통 수십 ms, 읽기가 느리면 그만큼) 다른 창이 저장하면 그 저장은 덮인다 — 여럿이 함께 그리게 되면 서버가 변경을 받아 입히게 한다
  const PEND = {};
  let drawView = null;      // 지금 화면 {note, saved} — 그림을 저장하는 뷰는 한 번에 하나
  const pendErr = () => Object.values(PEND).map(p => p.err).filter(Boolean);
  const okDraw = r => (r.ok ? r : Promise.resolve().then(() => r.json()).catch(e => ({ detail: '(까닭을 못 읽음: ' + e.message + ')' })).then(d => { throw new Error('HTTP ' + r.status + (d && d.detail ? ' ' + d.detail : '')); }));      // 서버가 댄 이유까지 화면에
  const readDraw = p => fetch(p.url + '?ns=' + encodeURIComponent(p.ns) + '&key=' + encodeURIComponent(p.key)).then(okDraw).then(r => r.json());
  const drawOf = s => (s && s.drawings) || s || {};
  const layersOf = s => (s && s.layers && (s.layers.ui || s.layers.strategy) ? s.layers : null);
  const isObj = x => !!x && typeof x === 'object';
  const uiDiff = (a, b) => { const o = {}; Object.keys(b).forEach(k => { const x = (a || {})[k], y = b[k]; if (!isObj(y)) { if (x !== y) o[k] = y; return; } const d = uiDiff(x, y); if (Object.keys(d).length) o[k] = d; }); return o; };
  const uiPut = (a, d) => { const o = Object.assign({}, a); Object.keys(d).forEach(k => { o[k] = isObj(d[k]) ? uiPut(o[k], d[k]) : d[k]; }); return o; };
  const uiOn = (l, p) => (p && p.ui ? Object.assign({}, l || p.layers, { ui: uiPut((l || p.layers || {}).ui, p.ui) }) : l);      // 저장본의 설정 위에 아직 못 간 칸만
  function sendDraw(id) {
    const p = PEND[id]; if (!p) return;
    let v, all; p.busy = true;
    readDraw(p).then(s => {
      v = p.v; all = p.all;
      const has = CT.hasAny(drawOf(s));
      if (!has && !p.copy) return;      // 화면 설정만 바꿨는데 이 종목의 저장본이 없다 — 설정만의 저장본은 만들지 않는다
      return fetch(p.url, { method: 'POST', headers: { 'Content-Type': 'application/json' },      // 서버에 아무것도 없으면 화면에 있던 것 전부가 새것이다
        body: JSON.stringify({ ns: p.ns, key: p.key, drawings: CT.apply(has ? drawOf(s) : p.copy, p.ops, p.all), layers: uiOn(layersOf(s), p) || p.layers }) }).then(okDraw);
    }).then(() => { p.tries = 0; if (p.all === all) p.all = 0; if (p.v === v) { delete PEND[id]; p.done(); if (drawView) drawView.saved(id); } })
      .catch(e => { p.tries++; p.err = p.key + (p.copy ? ' 그림을' : ' 화면 설정을') + ' 서버에 저장하지 못함 — ' + e.message + ' · 이 화면을 열어 둔 동안 다시 보냄'; })
      .finally(() => { p.busy = false; if (drawView) drawView.note(); if (PEND[id] === p) p.timer = setTimeout(() => sendDraw(id), p.tries ? Math.min(60, 5 * 2 ** (p.tries - 1)) * 1000 : 0); });
  }
  function queueDraw(id, o) {
    const p = PEND[id] || (PEND[id] = { v: 0, tries: 0, ops: {} }), ops = o.all ? {} : p.ops;
    Object.keys(o.ops || {}).forEach(t => { delete ops[t]; ops[t] = o.ops[t]; });      // 같은 그림은 마지막에 한 일이 이긴다
    if (p.ui && o.ui) o.ui = uiPut(p.ui, o.ui);
    Object.assign(p, o, { ops }); p.v++;
    // 한 종목의 저장은 차례로 — 앞 저장이 늦게 도착해 새것을 덮지 않게(D8). 보내는 중이면 끝난 뒤 이어 보낸다
    if (!p.busy) { clearTimeout(p.timer); p.timer = setTimeout(() => sendDraw(id), 800); }
    return p;
  }

  // v5 시리즈 어댑터 (addXxxSeries → addSeries(Type,opts,pane))
  const _mkPlugins = new WeakMap();
  // 눈금·십자선 글자 = 한국시각(화면의 다른 글자와 같게). 봉의 time 은 UTC 초 그대로 둔다 — 표시 맞춤과 그림 저장이 그 값을 쓴다.
  // dateOnly() = 시각이 없는 봉(주식 일·주·월봉): 날짜만 — 시각을 붙이면 없던 '09:00' 이 생긴다.
  // The month follows the language chosen on the screen (the page's lang attribute), not the browser's.
  function timeText(dateOnly) {
    const kst = t => new Date((t + 9 * 3600) * 1000).toISOString();
    return {
      cross: t => { const s = kst(t); return dateOnly() ? s.slice(0, 10) : `${s.slice(0, 10)} ${s.slice(11, t % 60 ? 19 : 16)} KST`; },
      tick: (t, type) => { const s = kst(t); return type === 0 ? s.slice(0, 4) : type === 1 ? new Date(s).toLocaleString(document.documentElement.lang || 'en', { month: 'short', timeZone: 'UTC' }) : type === 2 ? `${+s.slice(8, 10)}` : dateOnly() ? '' : s.slice(11, type === 4 ? 19 : 16); },
    };
  }
  // 가격 눈금의 자릿수: 1 이상 = 소수 2자리(예전 그대로), 그 아래는 유효 숫자 4자리쯤 — webapp chartModel.pricePrecision 과 같은 규칙(시험이 견준다)
  function fitPrice(series, price) {
    const d = !(price > 0) || price >= 1 ? 2 : Math.min(10, Math.ceil(-Math.log10(price)) + 3);
    if (series.options().priceFormat.precision !== d) series.applyOptions({ priceFormat: { type: 'price', precision: d, minMove: +`1e-${d}` } });      // 10 ** -4 는 옛 V8 에서 0.00009999… 라 라이브러리가 0.2054 를 0.9995 로 찍는다
  }
  function setMarkers(series, arr) {
    let h = _mkPlugins.get(series);
    if (!h) { h = LC.createSeriesMarkers(series, arr || []); _mkPlugins.set(series, h); }
    else h.setMarkers(arr || []);
  }

  // 지표 기본 스펙(전 superset). 호스트가 create 시 부분 override 가능.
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
    if (!priceEl) { console.error('[chart_view] priceEl 필수'); return null; }
    const $ = id => document.getElementById(id);
    const computeUrl = O.computeUrl || '/api/indicators/compute';
    const timeMode = O.timeMode || 'unix';
    const NS = O.persistNs || 'chart';
    const legendEl = O.legendEl || null, objtreeEl = O.objtreeEl || null;
    const indErr = l => { if (O.onIndErr) O.onIndErr(l); };

    // 인스턴스 상태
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

    // 시간 → 숫자(외삽용). unix=그대로, date='YYYY-MM-DD'→Date. (외삽은 unix 모드만 정확)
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
    // 봉 말고 다른 시리즈의 점이 바뀌거나 그 시리즈가 사라지면 시간축의 칸이 늘거나 줄지만, 라이브러리는 봉 자료가 바뀔 때만 표시의 칸을 다시 센다 → 다시 놓는다.
    // 자리마다 넣으면 빠진다(잔액 선 → 지표의 늦은 답 → 저장된 그림: 12-25 검수 RF-1·C-1·R-1) — 봉 아닌 시리즈를 만드는 두 함수와 지우는 한 함수에서만 한다
    const marks = () => { const h = S.markSer && _mkPlugins.get(S.markSer); return h ? h.markers() : []; };
    const reMark = () => { const a = marks(); if (a.length) setMarkers(S.markSer, a); };
    const putMarks = arr => { const s = priceSer(), h = S.markSer !== s && _mkPlugins.get(S.markSer); if (h) { h.detach(); _mkPlugins.delete(S.markSer); } setMarkers(S.markSer = s, arr); };      // 표시는 지금 보이는 시리즈(봉 또는 선)에 — 자료 없는 봉 시리즈에 두면 선 차트에서 안 그려진다
    const watch = s => { ['setData', 'update'].forEach(k => { const f = s[k].bind(s); s[k] = (...a) => { const r = f(...a); reMark(); return r; }; }); return s; };
    const addHist = (o, p) => watch(S.cPrice.addSeries(LC.HistogramSeries, o || {}, p));
    const addLine = (o, p) => watch(S.cPrice.addSeries(LC.LineSeries, o || {}, p));
    const rmSeries = s => { try { S.cPrice.removeSeries(s); } catch (e) { lost('선 지우기', e); } reMark(); };

    // ── 오실레이터 lazy 팬 ──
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
      else if (k === 'xr') { const pct = { priceFormat: { type: 'percent' } }; s = { r: H({ ...pct, color: 'rgba(120,123,134,0.45)' }), v: A({ ...pct, color: '#ffca28', lineWidth: 2, lastValueVisible: true }) }; }      // 막대 = 실제 폭, 선 = 그 봉이 열리기 전에 말한 폭
      else return null;
      try { Object.values(s)[0].getPane().setHeight(104); } catch (e) { lost('지표 칸 높이', e); }
      S.osc[k] = { s }; return S.osc[k];
    }
    function dropOsc(k) { const o = S.osc[k]; if (!o) return; Object.values(o.s).forEach(rmSeries); delete S.osc[k]; }

    // ── 그리기 도구의 자유 그림 부품(상자·글자·수직선·레이·포지션) — 그리는 법은 도구의 paint(d, P), P = 비트맵 좌표 ──
    class ShapePrimitive {
      constructor(d, paint) { this.d = d; this.paint = paint; }
      attached(pr) { this._c = pr.chart; this._s = pr.series; this._ru = pr.requestUpdate; } updateAllViews() {}
      paneViews() { const self = this; return [{ renderer() { return { draw(target) { target.useBitmapCoordinateSpace(sc => {
        if (!self._c) return; const ts = self._c.timeScale(), hr = sc.horizontalPixelRatio, vr = sc.verticalPixelRatio;
        const P = { x: t => { const v = ts.timeToCoordinate(t); return v == null ? null : v * hr; }, y: p => { const v = self._s.priceToCoordinate(p); return v == null ? null : v * vr; },
          hr, vr, W: sc.bitmapSize.width, H: sc.bitmapSize.height, ctx: sc.context };
        try { self.paint(self.d, P); } catch (e) { lost('도형 그리기', e); }
      }); } }; } }]; }
    }
    const _esc = s => ('' + (s == null ? '' : s)).replace(/[<>&"']/g, c => ({ '<': '&lt;', '>': '&gt;', '&': '&amp;', '"': '&quot;', "'": '&#39;' }[c]));
    const drawKey = () => NS + '.draw.' + (S.curSym || 'x');
    const drawSync = !!O.drawSync;   // 2026-10-09: 서버 영속 (/api/tv/drawings)
    const _syncUrl = O.drawUrl || '/api/tv/drawings';   // 12-18: 다른 백엔드면 옵션으로(공개 정리)
    const drawId = () => _syncUrl + '|' + NS + '|' + S.curSym;
    let readErr = '';      // 이 화면의 사정(읽기 실패·이름 모르는 봉) — 종목을 바꾸면 지운다. 저장 실패는 PEND 가 들고 있다
    const drawSay = m => { readErr = m; drawView.note(); };
    if (drawSync) drawView = {
      note: () => { if (O.onDrawErr) O.onDrawErr([readErr, ...pendErr()].filter(Boolean).join(' · ')); },
      saved: id => { if (!S._drawReady && id === drawId()) loadDraw(); },      // 읽지 못한 채 그린 것이 저장됐다 — 서버의 옛 그림도 화면에 올린다
    };
    const LS = {      // 이 브라우저의 사본 — 막힌 저장소에서도 그림은 그려져야 한다
      get: k => { try { return localStorage.getItem(k); } catch (e) { return null; } },
      set: (k, v) => { try { if (v == null) localStorage.removeItem(k); else localStorage.setItem(k, v); } catch (e) { lost('이 브라우저에 저장', e); } },
      draw: () => { try { return JSON.parse(LS.get(drawKey()) || 'null'); } catch (e) { return null; } },
    };
    // ── 그리기: 도구별 동작은 chart_tools.js 등록표(CT.TOOLS), 여기는 공통(추가·지우기·저장·복원·선택·편집·목록) ──
    // 저장 형식은 옛것 그대로(CT.serialize) — 스타일(color·w·label)은 편집했을 때만 붙고, 편집 안 한 수평선은 숫자.
    function serializeDraw() { return CT.serialize(S.drawings); }
    function priceSer() { return S.chartType === 'line' ? S.sLine : S.sCandle; }
    function gfx(d) {      // 도구가 쓰는 그리기 부품 — 부품 = {kind, s, h}(지울 때 kind 로 공통 처리)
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
      } catch (e) { lost('도형 지우기', e); } });
    }
    function addShape(k, data, save) {
      const d = Object.assign({}, data);
      try { d.parts = CT.TOOLS[k].build(d, gfx(d)); } catch (e) {      // LWC 클릭 콜백은 예외를 삼킨다
        console.error('[chart_view] 그리기 실패', k, e); if (save) return null;
        d.parts = [];      // 저장본에서 온 것은 못 그려도 목록에 남긴다 — 빼면 다음 저장이 서버에서도 지운다
      }
      S.drawings[k].push(d); if (save) saveDraw(); renderObjTree(); return d;
    }
    // 봉 종류가 바뀌어 가격 시리즈가 갈리면(봉 ↔ 선) 앞 시리즈에 붙은 그림은 안 보이고 고를 수도 없다 → 지금 시리즈로 다시 붙인다(D7)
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
      } catch (e) { console.warn('[chart_view] 그림 복원 실패', e); }
    }
    // 이 종목의 변경을 보낼 줄에 세운다. 저장이 끝나기 전에 창을 닫으면 다음에 '.unsent' 의 변경을 보고 이어서 보낸다
    const layersNow = () => { try { return (typeof O.layerProvider === 'function' && O.layerProvider()) || {}; } catch (e) { return {}; } };
    const seeUi = () => { S._ui = layersNow().ui || {}; };      // 바꾼 칸을 셀 기준 — 저장본에서 받은 설정·기본 지표는 사용자가 바꾼 것이 아니다
    seeUi(); S._own = S._ui;      // 사용자의 설정 = 저장본에서 온 것 + 사용자가 바꾼 칸. 전략의 기본 지표는 보여 주기만 하므로 넣지 않는다
    const putUi = ui => { if (drawSync && S.curSym && Object.keys(ui).length) queue({ ui }); };
    function queue(o) {
      const mark = drawKey() + '.unsent';
      const p = queueDraw(drawId(), Object.assign({ url: _syncUrl, ns: NS, key: S.curSym, layers: { ui: S._own }, done: () => LS.set(mark, null) }, o));
      LS.set(mark, JSON.stringify({ ops: p.ops, all: p.all, ui: p.ui, layers: p.layers }));
    }
    function saveDraw(all) {
      const now = serializeDraw(), old = S._drawSeen; S._drawSeen = now;
      if (!drawSync) { LS.set(drawKey(), JSON.stringify(now)); return; }
      if (!S.curSym) { drawSay('그린 것을 저장하지 않음 — 이 종목의 라이브 봉을 아직 받지 못해 어느 종목 것인지 알 수 없음'); return; }      // 그린 때의 종목으로 적는다 — 보내는 때(0.8초 뒤)에 읽으면 그사이 바꾼 종목의 그림을 덮었다
      const ops = all ? {} : CT.diff(old, now), copy = S._drawReady ? now : CT.apply(LS.draw() || old, ops);      // 서버본을 읽기 전의 화면은 전부가 아니다 — 사본에도 변경만 입힌다
      LS.set(drawKey(), JSON.stringify(copy));
      queue(all ? { all: Date.now(), copy } : { ops, copy });
    }
    function clearDraw(persist) {
      Object.values(S.drawings).forEach(arr => arr.forEach(removeParts));
      S.drawings = CT.empty();
      if (persist) { const blind = !S._drawReady; S._drawN = (S._drawN || 0) + 1; S._drawReady = true; saveDraw(blind); if (drawSync && S.curSym) drawSay(''); }      // 모두 지움 = 보이던 것 전부. 서버본을 아직 못 읽었으면 그 옛 그림도(늦은 답이 되살리지 않게, D1b)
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
      const e = O.indEditEl; if (!e) { const v = prompt('텍스트 라벨'); cb(v || null); return; }
      e.innerHTML = '<h4>텍스트 라벨</h4><input id="_txtIn" style="width:190px;background:#2a2e39;color:#d1d4dc;border:1px solid #363a45;border-radius:4px;padding:4px 6px"> <div class="btns"><button class="tg" id="_txtOk">확인</button></div>';
      e.style.display = 'block';
      const i = e.querySelector('#_txtIn'); i.focus();
      const done = () => { const v = i.value.trim(); e.style.display = 'none'; cb(v || null); };
      e.querySelector('#_txtOk').onclick = done;
      i.onkeydown = ev => { if (ev.key === 'Enter') done(); if (ev.key === 'Escape') { e.style.display = 'none'; cb(null); } };
    }
    function loadDraw() {
      clearDraw(false); shapeDone(); S.measureA = null;      // 앞 종목에서 찍다 만 점·열린 글자 칸은 버린다(고른 도구는 그대로, D4·D12)
      if (O.indEditEl) O.indEditEl.style.display = 'none';
      const n = S._drawN = (S._drawN || 0) + 1, id = drawId();      // 늦게 온 앞 종목·앞 주기의 답은 버린다
      S._drawReady = false; S._drawSeen = null;
      if (drawSync) drawSay('');
      if (drawSync && !S.curSym) return;      // 종목 이름을 모르는 봉 — 이름 없이 적어 둔 것은 어느 종목 것인지 모른다
      if (!drawSync) { restoreDraw(LS.draw()); return; }
      const left = LS.get(drawKey() + '.unsent');
      if (!PEND[id] && left) {      // 지난번에 저장이 끝나기 전에 창이 닫혔다
        let m = null; try { m = JSON.parse(left); } catch (e) { lost('못 보낸 그림 읽기(사본 전체를 다시 보냄)', e); }
        if (m && m.all && !(Date.now() - m.all < 36e5)) { m.all = 0; drawSay('지난번에 누른 모두 지움은 서버에 닿지 못했고 한 시간이 넘어 적용하지 않음'); }      // 그사이 다른 기기에서 그린 것까지 말없이 지웠다(R2-B)
        const copy = LS.draw() || {};
        queue(m && m.ops ? Object.assign(m, Object.keys(m.ops).length || m.all ? { copy } : {}) : { ops: CT.diff(null, copy), copy });
      }
      const kept = (PEND[id] && PEND[id].copy) || LS.draw();
      const show = s => { clearDraw(false); restoreDraw(s); S._drawSeen = serializeDraw(); };
      const mine = s => { const p = PEND[id]; return p ? CT.apply(s, p.ops, p.all) : s; };      // 읽는 동안 그리고 지운 것도 함께
      if (PEND[id]) show(mine(kept));      // 아직 못 간 변경이 든 사본 — 읽는 동안에도 보인다
      readDraw({ url: _syncUrl, ns: NS, key: S.curSym }).then(s => {
        if (n !== S._drawN) return;
        const d = drawOf(s), p = PEND[id];
        show(mine(CT.hasAny(d) ? d : kept)); S._drawReady = true;
        const layers = uiOn(layersOf(s), p);
        if (typeof O.onLayers === 'function' && layers) { S._own = uiPut(S._own, layers.ui || {}); O.onLayers(layers); seeUi(); }
      }).catch(e => {
        if (n !== S._drawN) return;
        show(mine(kept));
        drawSay('저장된 그림을 읽지 못함 — ' + e.message + (CT.hasAny(kept) ? ' · 이 브라우저의 사본을 보임' : '') + ' · 종목을 다시 고르면 다시 읽음');
      });
    }
    // 미리보기(추세/피보/채널) — freeze 가드: autoscale 차단 + rAF 코얼레스
    let drawPreview = null, _prevRAF = null, _prevPend = null;
    function clearPreview() { if (_prevRAF) { cancelAnimationFrame(_prevRAF); _prevRAF = null; } _prevPend = null; if (drawPreview) { rmSeries(drawPreview); drawPreview = null; } }
    function updatePreview(t2, p2) {
      if (!S.drawTmp) return; _prevPend = { t2, p2 }; if (_prevRAF) return;
      _prevRAF = requestAnimationFrame(() => { _prevRAF = null; const d = _prevPend; if (!d || !S.drawTmp) return;
        if (!drawPreview) drawPreview = addLine({ color: '#ffeb3b', lineWidth: 1, lineStyle: 2, priceLineVisible: false, lastValueVisible: false, crosshairMarkerVisible: false, autoscaleInfoProvider: () => null });
        const a = toNum(S.drawTmp.t) <= toNum(d.t2) ? [{ time: S.drawTmp.t, value: S.drawTmp.p }, { time: d.t2, value: d.p2 }] : [{ time: d.t2, value: d.p2 }, { time: S.drawTmp.t, value: S.drawTmp.p }];
        try { drawPreview.setData(a); } catch (e) { lost('미리보기', e); } });
    }
    let chPrev1 = null, chPrev2 = null, _chRAF = null, _chPend = null;
    function clearChPreview() { if (_chRAF) { cancelAnimationFrame(_chRAF); _chRAF = null; } _chPend = null; [chPrev1, chPrev2].forEach(s => { if (s) rmSeries(s); }); chPrev1 = chPrev2 = null; }
    function _chSeries() { return addLine({ color: '#42a5f5', lineWidth: 1, lineStyle: 2, priceLineVisible: false, lastValueVisible: false, crosshairMarkerVisible: false, autoscaleInfoProvider: () => null }); }
    function updateChPreview(t, p) {
      if (!S.drawTmp) return; _chPend = { t, p }; if (_chRAF) return;
      _chRAF = requestAnimationFrame(() => { _chRAF = null; const d = _chPend; if (!d || !S.drawTmp) return;
        if (!S.drawTmp2) { if (!chPrev1) chPrev1 = _chSeries();
          const a = toNum(S.drawTmp.t) <= toNum(d.t) ? [{ time: S.drawTmp.t, value: S.drawTmp.p }, { time: d.t, value: d.p }] : [{ time: d.t, value: d.p }, { time: S.drawTmp.t, value: S.drawTmp.p }];
          try { chPrev1.setData(a); } catch (e) { lost('미리보기', e); } }
        else { const aa = toNum(S.drawTmp.t), bb = toNum(S.drawTmp2.t), slope = (bb !== aa) ? (S.drawTmp2.p - S.drawTmp.p) / (bb - aa) : 0;
          const off = d.p - (S.drawTmp.p + slope * (toNum(d.t) - aa));
          const e = _lineEndpoints(S.drawTmp.t, S.drawTmp.p, S.drawTmp2.t, S.drawTmp2.p, timeMode === 'unix' ? 'extended' : 'trend');
          if (!chPrev1) chPrev1 = _chSeries(); if (!chPrev2) chPrev2 = _chSeries();
          try { chPrev1.setData([{ time: e[0][0], value: e[0][1] }, { time: e[1][0], value: e[1][1] }]); } catch (_e) { lost('미리보기', _e); }
          try { chPrev2.setData([{ time: e[0][0], value: e[0][1] + off }, { time: e[1][0], value: e[1][1] + off }]); } catch (_e) { lost('미리보기', _e); } } });
    }
    function findNearest(x, y) {
      const ts = S.cPrice.timeScale(), sc = priceSer(), TH = 12; let best = null, bestD = TH;
      const P = { x: t => ts.timeToCoordinate(t), y: p => sc.priceToCoordinate(p) };
      Object.keys(CT.TOOLS).forEach(k => S.drawings[k].forEach((d, i) => {
        let dd = null; try { dd = CT.TOOLS[k].hit(d, P, x, y); } catch (e) { lost('그림 고르기', e); }
        if (dd != null && dd < bestD) { bestD = dd; best = { k, i }; }
      }));
      return best;
    }
    function deleteNearest(x, y) { const b = findNearest(x, y); if (!b) return false; objDelete(b.k, b.i); return true; }
    // ── 그린 객체 편집(11-26 사용자 요청): 색·굵기·라벨을 제자리에서 바꾼다(재생성 안 함 → 순서·좌표 불변) ──
    const PALETTE = ['#ffeb3b', '#ef5350', '#26a69a', '#2962ff', '#ab47bc', '#ffffff'];
    function styleObj(k, i, st, save) {
      const d = S.drawings[k][i]; if (!d) return; Object.assign(d, st);
      const lo = Object.assign({}, d.color ? { color: d.color } : {}, d.w ? { lineWidth: d.w } : {});
      try {
        d.parts.forEach(x => { if (x.kind === 'pl' || x.kind === 'ser') x.h.applyOptions(lo); });
        if (CT.TOOLS[k].restyle) CT.TOOLS[k].restyle(d, d.parts);
        d.parts.forEach(x => { if (x.kind === 'prim' && x.h._ru) x.h._ru(); });
      } catch (e) { lost('그림 모양 바꾸기', e); }
      if (save) { saveDraw(); renderObjTree(); }
    }
    function selectAt(x, y) {
      const e = O.indEditEl, b = findNearest(x, y); if (!e) return false;
      if (!b) { if (e.dataset.sel) { e.style.display = 'none'; delete e.dataset.sel; } return false; }
      const T = CT.TOOLS[b.k], d = S.drawings[b.k][b.i], lbl = !!T.label;
      const cur = d.label || (T.labelOf ? T.labelOf(d) : '') || '';
      e.innerHTML = '<h4>그림 편집</h4><div class="prow" id="_deC">' + PALETTE.map(c => `<span data-dec="${c}" style="display:inline-block;width:18px;height:18px;border-radius:4px;cursor:pointer;background:${c};outline:${(d.color || '') === c ? '2px solid #d1d4dc' : 'none'}"></span>`).join('') + '</div>'
        + '<div class="prow"><label>굵기</label><span>' + [1, 2, 3, 4].map(w => `<button class="tg" data-dew="${w}" style="${(d.w || 0) === w ? 'background:#2962ff' : ''}">${w}</button>`).join(' ') + '</span></div>'
        + (lbl ? `<div class="prow"><label>라벨</label><input id="_deL" value="${_esc(cur)}"></div>` : '')
        + '<div class="btns"><button class="tg" data-ded="1">삭제</button><button class="tg" data-dex="1">닫기</button></div>';
      e.dataset.sel = b.k + ':' + b.i;
      const r = priceEl.getBoundingClientRect(); e.style.left = Math.min(r.left + x + 12, window.innerWidth - 300) + 'px'; e.style.top = Math.min(r.top + y + 12, window.innerHeight - 200) + 'px';
      e.style.display = 'block';
      e.onclick = ev => { const t = ev.target; ev.stopPropagation();   // 다시 그리면 t가 DOM에서 빠져 호스트가 '바깥 클릭'으로 닫음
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
      if (O.indEditEl && O.indEditEl.dataset.sel) { O.indEditEl.style.display = 'none'; delete O.indEditEl.dataset.sel; }   // 인덱스가 밀리므로 열린 편집 막대 닫기
    }
    function renderObjTree() {
      if (!objtreeEl) return; const rows = [];
      Object.keys(CT.TOOLS).forEach(k => S.drawings[k].forEach((d, i) => rows.push(
        `<div class="otrow"><span class="oth">${_esc(CT.TOOLS[k].name(d, i))}</span><span class="otx" data-otk="${k}" data-oti="${i}" title="삭제">✕</span></div>`)));
      if (!rows.length) { objtreeEl.style.display = 'none'; objtreeEl.innerHTML = ''; return; }
      objtreeEl.style.display = 'block'; objtreeEl.innerHTML = `<div class="othd">오브젝트 트리 (${rows.length})</div>` + rows.join('');
    }

    // ── 지표: 서버 drift-0 registry 단일 진실원 ──
    const xrOn = () => S.ind.xr.show && S.curItv === '2h' && /^(BTC|ETH|SOL)USDT/.test(S.curSym);      // 예상 폭은 재 본 자리에서만(M99)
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
      if (S._indOf !== S.lastKey) {      // 앞 종목의 선은 답을 기다리지 않고 비운다 — 답이 실패하거나 안 오면 새 종목의 봉 위에 남았다
        S._indOf = S.lastKey; [S.ov, ...Object.values(S.osc).map(x => x.s)].flatMap(x => Object.values(x)).forEach(s => s.setData([])); indErr([]);
      }
      if (!o.length || !specs.length) { S._indOk = ++S._indSeq; indErr([]); return; }      // 물을 것이 없어져도 앞 봉의 늦은 답은 버린다 — 예상 폭만 켠 채 주기를 바꾸면 앞 봉의 값이 새 봉에 그려졌다(Neon 12-25 4번)
      const fp = o.length + '|' + o.at(-1).time + '|' + o.at(-1).c + '|' + S.lastKey + '|' + JSON.stringify(specs);
      if (fp === S._indFp) return;
      const seq = ++S._indSeq, key = S.lastKey;
      const bad = m => { if (key === S.lastKey && seq > S._indOk) indErr([['', m]]); };      // 다음 물음이 나갔어도, 그 뒤에 된 것이 없으면 실패를 말한다
      const candles = o.map(x => ({ t: x.time, o: x.o, h: x.h, l: x.l, c: x.c, v: x.v }));
      fetch(computeUrl, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ candles, indicators: specs }), signal: AbortSignal.timeout(20000) })
        .then(r => r.json()).then(d => {
          if (d.error || !d.results) { bad(d.error || '모르는 답'); return; }
          if (seq !== S._indSeq) return;
          const fail = _applyServerInd(d.results); S._indFp = fp; S._indOk = seq;      // 다 그린 뒤에 '됨' — 먼저 적으면 그리다 실패한 것을 bad 가 말하지 않는다
          indErr(specs.map(x => [x.id, !d.results[x.id] ? '답에 없음' : d.results[x.id].error]).filter(x => x[1]).concat(fail ? [['', '그리기 실패 — ' + fail.message]] : []));
        }).catch(e => bad(e.message));
    }
    function _applyServerInd(R) {
      const g = (id, k) => { const r = R[id]; return (r && r.series && r.series[k]) || null; };
      let fail = null;
      const set = (series, arr) => { try { series.setData(arr ? ld(arr) : []); } catch (e) { fail = fail || e; } };      // 하나가 안 그려져도 나머지는 그리고, 끝에 알린다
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

    // ── 렌더 ──
    function _recompute() {
      const o = S.data; S.times = o.map(c => c.time);
      const disp = (S.chartType === 'ha') ? heikinAshi(o) : o;
      const cd = disp.map((x, i) => ({ time: S.times[i], open: x.o, high: x.h, low: x.l, close: x.c }));
      if (S.chartType === 'line') { S.sLine.setData(o.map((x, i) => ({ time: S.times[i], value: x.c }))); S.sCandle.setData([]); }
      else { S.sCandle.setData(cd); S.sLine.setData([]); }
      S.lastCandle = o.length ? { open: o.at(-1).o, high: o.at(-1).h, low: o.at(-1).l, close: o.at(-1).c } : null;
      S.sVol.setData(S.volShow ? o.map((x, i) => ({ time: S.times[i], value: x.v, color: x.c >= x.o ? 'rgba(38,166,154,0.45)' : 'rgba(239,83,80,0.45)' })) : []);
      const I = S.ind;
      // skipInd = 대량봉(코인 전구간 백테 srBtCandles) 시 지표 생략 — setData freeze 방지.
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
    const restBar = () => ohlc(S.data[S.legendAt]) || S.lastCandle;      // 십자선이 없을 때 머리말의 봉 = 리플레이 커서 봉, 아니면 끝 봉
    function renderLegend(c) {
      if (O.onLegend) { O.onLegend(c); return; }
      if (!legendEl) return; if (!c) { legendEl.innerHTML = ''; return; }
      const cls = c.close >= c.open ? 'g' : 'r', ch = (c.close / c.open - 1) * 100;
      legendEl.innerHTML = `<span class="ttl">${S.curSym} · ${S.curItv}</span>　<span class="${cls}">${CT.pct(ch)}</span><br>O <span class="${cls}">${CT.px(c.open)}</span>　H <span class="${cls}">${CT.px(c.high)}</span>　L <span class="${cls}">${CT.px(c.low)}</span>　C <span class="${cls}">${CT.px(c.close)}</span>`;
    }
    function applyLog() { try { S.cPrice.priceScale('right').applyOptions({ mode: S.logScale ? LC.PriceScaleMode.Logarithmic : LC.PriceScaleMode.Normal }); } catch (e) { lost('로그 눈금', e); } }

    // ── 초기화 ──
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

      // 선 차트의 점에는 종가뿐이라 머리말이 'NaN%' 였다 → 그 시각의 봉을 자료에서 찾는다
      S.cPrice.subscribeCrosshairMove(p => { const c = p.seriesData && p.seriesData.get(priceSer()); renderLegend(!c ? restBar() : c.open == null ? ohlc(S.data.find(x => x.time === p.time)) || restBar() : c); });
      S.cPrice.subscribeCrosshairMove(p => { if (p.paneIndex) return; if (!S.drawTmp || !p.point || p.time === undefined) return; const pr = priceSer().coordinateToPrice(p.point.y); if (pr == null) return; const pv = (curTool() || {}).preview; if (pv === 'line') updatePreview(p.time, pr); else if (pv === 'channel') updateChPreview(p.time, pr); });
      S.cPrice.subscribeClick(onClick);
      // 짧은 간격 두 클릭은 LWC가 dblclick으로만 보낸다 → 그리기 두 번째 점이 사라지던 원인(11-26). onClick은 그리기/측정 모드 아니면 무동작
      if (S.cPrice.subscribeDblClick) S.cPrice.subscribeDblClick(onClick);
      priceEl.addEventListener('contextmenu', e => { if (S.drawMode && S.drawTmp) { shapeDone(); setDrawMode(null); e.preventDefault(); return; } const r = priceEl.getBoundingClientRect(); if (deleteNearest(e.clientX - r.left, e.clientY - r.top)) e.preventDefault(); });
      if (objtreeEl) objtreeEl.addEventListener('click', e => { const x = e.target.closest('.otx'); if (x) objDelete(x.dataset.otk, +x.dataset.oti); });
      applyLog();
    }
    function onClick(p) {
      if (p.paneIndex) return;
      // 측정자 — 두 점 % + 봉수
      if (S.drawMode === 'measure') {
        if (!p.point || p.time === undefined) return; const price = priceSer().coordinateToPrice(p.point.y); if (price == null) return;
        if (!S.measureA) { S.measureA = { t: p.time, p: price }; if (O.measureEl) O.measureEl.textContent = '측정: 두 번째 점 클릭…'; }
        else { const pct = (price / S.measureA.p - 1) * 100; let bars = '';
          const a = toNum(S.measureA.t), b = toNum(p.time); bars = ' · ' + S.data.filter(c => { const tn = toNum(c.time); return (tn >= a && tn <= b) || (tn >= b && tn <= a); }).length + '봉';
          if (O.measureEl) O.measureEl.textContent = `측정 Δ ${CT.pct(pct)}${bars} · ${CT.px(S.measureA.p)}→${CT.px(price)}`;
          S.measureA = null; }
        return;
      }
      if (!S.drawMode) { if (p.point) selectAt(p.point.x, p.point.y); return; }
      if (!p.point || p.time === undefined) return;
      const price = priceSer().coordinateToPrice(p.point.y); if (price == null) return;
      // 'alert' = 드로잉 아님 — 호스트(코인 가격알림) 콜백에 위임 후 모드 해제.
      if (S.drawMode === 'alert') { if (O.onAlert) O.onAlert(price); setDrawMode(null); return; }
      const mode = CT.MODES[S.drawMode], T = mode && CT.TOOLS[mode.tool]; if (!T) return;
      S.drawPts.push({ t: p.time, p: price });
      if (S.drawPts.length === 1) S.drawTmp = S.drawPts[0]; else if (S.drawPts.length === 2) S.drawTmp2 = S.drawPts[1];   // 미리보기가 읽는 점
      if (S.drawPts.length < T.pts) return;
      const pts = S.drawPts.slice();
      const n = S._drawN;
      if (T.ask === 'text') askText(txt => { if (txt && n === S._drawN) addShape(mode.tool, T.from(pts, Object.assign({}, mode, { text: txt })), true); shapeDone(); });
      else { addShape(mode.tool, T.from(pts, mode), true); shapeDone(); }
    }
    // 도형 완성 후에도 도구 유지(11-26 사용자: '다시 누르기 전까지') — 진행 중 점만 비운다. 끄기 = 같은 도구 재클릭·Esc·우클릭
    function shapeDone() { S.drawTmp = null; S.drawTmp2 = null; S.drawPts = []; clearPreview(); clearChPreview(); }
    function curTool() { const m = CT.MODES[S.drawMode]; return m && CT.TOOLS[m.tool]; }
    function setDrawMode(m) {
      S.drawMode = (S.drawMode === m) ? null : m; S.drawTmp = null; S.drawTmp2 = null; S.drawPts = []; S.measureA = null;
      clearPreview(); clearChPreview();
      priceEl.style.cursor = S.drawMode ? 'crosshair' : '';
      if (O.onDrawMode) O.onDrawMode(S.drawMode);
    }

    initSingle();

    // ── 공개 API ──
    return {
      // candles: [{time,o,h,l,c,v}] (time=LWC-ready) 또는 [{t,o,h,l,c,v}](t=ISO/date, timeMode로 변환).
      // meta: {isNew, symbol, interval, dateOnly, preserveZoom, zoomShift, skipIndicators} — dateOnly = 이 봉들은 시각이 없다(주식 일·주·월봉)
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
        if (!isNew && meta.preserveZoom) { try { sv = S.cPrice.timeScale().getVisibleLogicalRange(); } catch (e) { lost('보던 자리 지키기', e); } }
        _recompute();
        if (isNew) { try { S.cPrice.timeScale().fitContent(); } catch (e) { lost('화면 맞추기', e); } loadDraw(); }
        else if (symNew) loadDraw();      // 라이브 봉 없이 백테 봉부터 온 새 종목 — 앞 종목의 그림을 남기지 않는다
        else if (sv) { const sh = meta.zoomShift || 0; try { S.cPrice.timeScale().setVisibleLogicalRange({ from: sv.from + sh, to: sv.to + sh }); } catch (e) { lost('보던 자리 지키기', e); } }
        renderLegend(restBar());
      },
      // ⚡체결로 만든 끝 봉 하나 — 화면만이 아니라 자료(S.data)에도 넣는다. 화면에만 그리면 봉 종류·지표를 바꿀 때 그 봉이 사라졌다(묶음 12 검수 P-3)
      tick(b) {
        const o = S.data, last = o[o.length - 1]; if (last && b.time < last.time) return;
        if (last && b.time === last.time) o[o.length - 1] = b; else { o.push(b); S.times.push(b.time); }
        const x = S.chartType === 'ha' ? heikinAshi(o)[o.length - 1] : b;
        priceSer().update(S.chartType === 'line' ? { time: b.time, value: b.c } : { time: b.time, open: x.o, high: x.h, low: x.l, close: x.c });
        if (S.volShow) S.sVol.update({ time: b.time, value: b.v, color: b.c >= b.o ? 'rgba(38,166,154,0.45)' : 'rgba(239,83,80,0.45)' });
        S.lastCandle = ohlc(b);
      },
      setLegendBar(i) { S.legendAt = i; renderLegend(restBar()); },      // 리플레이 커서 봉(null = 끝 봉)
      setShow(key, on) { if (S.ind[key]) { S.ind[key].show = !!on; S._indFp = ''; _recompute(); } },
      setParam(key, field, val) { if (S.ind[key] && field in S.ind[key]) { S.ind[key][field] = val; S._indFp = ''; _recompute(); } },
      setColor(key, color) { if (S.ind[key]) { S.ind[key].color = color; S._indFp = ''; _recompute(); } },
      // 벌크 지표 설정(코인 CFG/show 모델 → 모듈 ind 매핑용). volOn 지정 시 볼륨 토글도 반영.
      setIndConfig(indPartial, volOn) {
        Object.keys(indPartial || {}).forEach(k => { if (S.ind[k]) Object.assign(S.ind[k], indPartial[k]); });
        if (volOn !== undefined) S.volShow = !!volOn;
        S._indFp = ''; _recompute();
      },
      setShowVolume(on) { S.volShow = !!on; _recompute(); },
      setChartType(t) { const a = marks(), s0 = priceSer(); S.chartType = t; _recompute(); putMarks(a); if (priceSer() !== s0) moveDraw(); },
      // 화면 설정은 그림과 같은 저장본에 있다 — 설정만 바꾸면 다음 읽기에 그린 때의 설정으로 되돌아갔다(D9). 바꾼 칸만 보내고 그림은 건드리지 않는다. seen = 사용자가 바꾼 것이 아님(저장본·기본 지표) → 기준만 옮긴다
      saveLayers(seen, whole, wait) {      // whole = 사용자가 프리셋을 골랐다: 이미 그렇게 보이던 칸도 고른 것이다. wait = 새 종목의 봉을 기다리는 중 — 앞 종목에 저장하지 않되 사용자의 것으로는 기억한다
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
      candleSeries: () => S.cPrice,   // (별칭 없음 — chart 반환. priceSeries가 실제 시리즈)
      addLine: opts => addLine(opts),   // 코인 compare/replay-equity 오버레이용(인스턴스 cPrice)
      removeSeries: rmSeries,
      setMarkers: putMarks,
      markers: marks,   // 지금 그려진 표시 — 캔버스라 글자로는 못 읽는다
      priceScale: id => S.cPrice.priceScale(id),
    };
  }

  // ── 정적 헬퍼: 코인 split/funding/돋보기 등 별도 차트가 공통 스타일·어댑터를 재사용 ──
  function mkChart(el, opts) {      // opts.dateOnly = 날짜만(주식 일·주·월봉)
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
