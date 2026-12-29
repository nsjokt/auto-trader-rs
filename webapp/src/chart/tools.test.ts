// M79 P5: drawing tool registry (dashboard/chart_tools.js) — round trip in the old saved format · tool specs · pick distance · position numbers
import { describe, expect, it } from 'vitest';
// @ts-ignore — script for both browser and node
import CTmod from '../../../dashboard/chart_tools.js';
// @ts-ignore — source text check
import chartViewSrc from '../../../dashboard/chart_view.js?raw';
import { fmtPx } from './model';
const CT: any = CTmod;

// exactly the shape the old chart_view.js (before 12-17) saved — the server /api/tv/drawings and localStorage already hold this shape
const OLD = {
  h: [100.5, { price: 101, color: '#ef5350', label: 'resistance' }],
  t: [{ t1: 10, p1: 1, t2: 20, p2: 2, kind: 'trend' }, { t1: 10, p1: 1, t2: 20, p2: 3, kind: 'ray', w: 2 }],
  f: [{ p1: 5, p2: 9 }],
  c: [{ t1: 1, p1: 1, t2: 3, p2: 3, t3: 2, p3: 5 }],
  r: [{ t1: 1, p1: 1, t2: 2, p2: 2, color: '#26a69a' }],
  x: [{ t: 5, p: 5, text: 'note' }],
};

const roundTrip = (s: any) => {
  const dr: any = CT.empty();
  CT.restoreList(s).forEach((it: any) => dr[it.key].push(Object.assign({}, it.data, it.style)));
  return CT.serialize(dr);
};

describe('chart_tools registry', () => {
  it('old saved copy → restore → save = not one character differs (new tool keys are not added when empty)', () => {
    expect(JSON.stringify(roundTrip(OLD))).toBe(JSON.stringify(OLD));
  });
  it('a trend line without kind in an old saved copy = saved as trend (same as the old addTrend) · empty old keys are always saved', () => {
    expect(roundTrip({ t: [{ t1: 1, p1: 1, t2: 2, p2: 2 }] })).toEqual({ h: [], t: [{ t1: 1, p1: 1, t2: 2, p2: 2, kind: 'trend' }], f: [], c: [], r: [], x: [] });
  });
  it('a new tool gets its key only when it has drawings, and round-trips', () => {
    const s = { ...roundTrip({}), v: [{ t: 7 }], hr: [{ t: 3, p: 4, label: 'L' }], pos: [{ t1: 1, t2: 9, entry: 100, stop: 95, target: 110 }] };
    expect(roundTrip(s)).toEqual(s);
  });
  it('server copy test = the old rule (a key present, even with an empty array, is a server copy)', () => {
    expect(CT.hasAny({ h: [] })).toBe(true); expect(CT.hasAny({})).toBe(false); expect(CT.hasAny(null)).toBe(false);
  });
  it('every tool has spec functions, and button keys point only to tools that exist', () => {
    for (const [k, T] of Object.entries<any>(CT.TOOLS)) {
      for (const f of ['from', 'ser', 'load', 'build', 'hit', 'name']) expect(typeof T[f], `${k}.${f}`).toBe('function');
      expect([1, 2, 3]).toContain(T.pts);
    }
    for (const m of Object.values<any>(CT.MODES)) expect(CT.TOOLS[m.tool]).toBeTruthy();
  });
  it('click points → data → save → restore = the same data (all tools)', () => {
    const pts = [{ t: 10, p: 100 }, { t: 20, p: 90 }, { t: 30, p: 120 }];
    for (const [k, T] of Object.entries<any>(CT.TOOLS)) {
      const d = T.from(pts.slice(0, T.pts), { text: 'a' });
      expect(T.load(JSON.parse(JSON.stringify(T.ser(d)))), k).toEqual(d);
    }
  });
  it('ray and extended line buttons = trend line tool + kind', () => {
    const T = CT.TOOLS.t, p = [{ t: 1, p: 1 }, { t: 2, p: 2 }];
    expect(T.from(p, CT.MODES.ray).kind).toBe('ray'); expect(T.from(p, CT.MODES.ext).kind).toBe('extended'); expect(T.from(p, CT.MODES.t).kind).toBe('trend');
  });
});

describe('pick distance (fake projection: screen coordinate = time and price as they are)', () => {
  const P = { x: (t: number) => t, y: (p: number) => p };
  it('horizontal line, vertical line, ray, box, position', () => {
    expect(CT.TOOLS.h.hit({ price: 50 }, P, 0, 47)).toBe(3);
    expect(CT.TOOLS.v.hit({ t: 10 }, P, 14, 0)).toBe(4);
    expect(CT.TOOLS.hr.hit({ t: 10, p: 50 }, P, 30, 52)).toBe(2);              // right of the start = horizontal distance does not matter
    expect(CT.TOOLS.hr.hit({ t: 10, p: 50 }, P, 7, 46)).toBe(5);               // left = distance to the start (3-4-5)
    expect(CT.TOOLS.r.hit({ t1: 0, p1: 0, t2: 10, p2: 10 }, P, 5, 12)).toBe(2);
    expect(CT.TOOLS.pos.hit({ t1: 0, t2: 10, entry: 50, stop: 40, target: 70 }, P, 5, 60)).toBe(0);   // inside the box
    expect(CT.TOOLS.t.hit({ t1: 0, p1: 0, t2: 10, p2: 0 }, { x: () => null, y: (p: number) => p }, 5, 5)).toBeNull();   // off screen
  });
  it('a channel uses the nearer of its two lines', () => {
    const d = { t1: 0, p1: 0, t2: 10, p2: 0, t3: 5, p3: 20 };
    expect(CT.channelOffset(d)).toBe(20);
    expect(CT.TOOLS.c.hit(d, P, 5, 18)).toBe(2);
  });
});

describe('long and short position numbers', () => {
  it('long: target above, stop below → risk/reward', () => {
    const s = CT.posStats({ entry: 100, stop: 95, target: 110 });
    expect(s.side).toBe('long'); expect(s.rr).toBeCloseTo(2); expect(s.tgtPct).toBeCloseTo(10); expect(s.stopPct).toBeCloseTo(-5);
  });
  it('short: target below, stop above', () => {
    const s = CT.posStats({ entry: 100, stop: 104, target: 88 });
    expect(s.side).toBe('short'); expect(s.rr).toBeCloseTo(3);
  });
  it('stop on the same side as the target = no risk/reward', () => {
    expect(CT.posStats({ entry: 100, stop: 105, target: 110 }).rr).toBeNull();
  });
  it('target click left of the entry = box up to the stop click time', () => {
    const d = CT.TOOLS.pos.from([{ t: 10, p: 100 }, { t: 20, p: 95 }, { t: 5, p: 110 }]);
    expect(d.t2).toBe(20);
  });
});

// 12-25: stock daily bars come as float32, so 61.51 arrives as 61.5099983215332 — the legend printed it as is (found in a screenshot)
describe('price text (CT.px) — chart legend', () => {
  it('the float32 tail of stock bars is not shown in the legend', () => {
    expect(CT.px(61.5099983215332)).toBe('61.51');
    expect(CT.px(62.21500015258789)).toBe('62.215');
    expect(CT.px(181.47999572753906)).toBe('181.48');
  });
  it('coin values as they are — no digits lost (below 1, up to 6 significant digits)', () => {
    for (const v of [59.79, 104523.45, 3456.78, 2.1234, 0.31234, 0.00001234, 150000000, 60, -12.5]) expect(CT.px(v), String(v)).toBe(String(v));
  });
  it('does not throw on a non-number (the legend draws on every crosshair move)', () => {
    for (const v of [undefined, null, NaN, 'x']) expect(CT.px(v)).toBe('–');
  });
  it('same rule as the price text of the side cell (fmtPx) — one value does not look different on one screen', () => {
    for (const v of [61.5099983215332, 63.09000015258789, 104523.456, 3456.789, 612.3456, 2.12345678, 0.123456, 999.99999, 100, 1]) expect(CT.px(v), String(v)).toBe(fmtPx(v));
  });
  it('all four legend values (open, high, low, close) pass through this function (source text)', () => {
    const line = (chartViewSrc as string).split('\n').find(l => l.includes('legendEl.innerHTML = `<span class="ttl">'))!;
    for (const k of ['open', 'high', 'low', 'close']) expect(line).toContain(`CT.px(c.${k})`);
    expect(line).not.toMatch(/>\$\{c\.(open|high|low|close)\}</);
  });
});
