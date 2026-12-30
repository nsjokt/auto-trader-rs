import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import type { Stats } from '../api';
import StatsBar from '../components/StatsBar';
import { LOCALES, getLang, setLang, setNames, srv, t } from '.';

const raw = import.meta.glob<string>(['../**/*.{ts,tsx}', '../../../dashboard/chart_*.js', '!../**/*.test.{ts,tsx}', '!./locales/*'], { query: '?raw', import: 'default', eager: true });
/** Every literal handed to t( … ), tr( … ) or msg( … ) in the screen code and the chart scripts. */
function used(): Set<string> {
  const keys = new Set<string>();
  for (const text of Object.values(raw)) for (const m of text.matchAll(/\b(?:t|msg|tr)\(\s*(['"`])((?:\\.|(?!\1).)*)\1/g)) keys.add(m[2].replace(/\\(.)/g, '$1'));
  return keys;
}

// the tests run without a browser: stand-ins for the page and its storage
const page = { documentElement: { lang: '' } };
const kept: Record<string, string> = {};
vi.stubGlobal('document', page);
vi.stubGlobal('localStorage', { getItem: (k: string) => kept[k] ?? null, setItem: (k: string, v: string) => { kept[k] = v; } });

describe('i18n', () => {
  afterEach(() => setLang('en'));
  it('shows English by default and the chosen language after a switch', () => {
    expect([getLang(), t('Home')]).toEqual(['en', 'Home']);
    setLang('ko');
    expect([t('Home'), page.documentElement.lang, kept['at.lang']]).toEqual(['홈', 'ko', 'ko']);
  });
  it('falls back to English for a missing entry and fills slots after translating', () => {
    setLang('ko');
    expect(t('No such entry {n}', { n: 3 })).toBe('No such entry 3');
    expect(t('{a} of {b}', { a: 1 })).toBe('1 of {b}');
  });
  it('refuses a language that has no file', () => {
    expect(() => setLang('xx')).toThrow('unknown language xx');
    expect(getLang()).toBe('en');
  });
  it('draws a real screen in Korean after a switch and in English again after switching back', () => {
    const stats = { n: 4, pnl_usd: 12, wins: 3, winrate: 0.75, avg_pnl_usd: 3, worst_pnl_usd: -2, avg_pct: 1, pnl_pct: 1.2 } as Stats;
    const draw = () => renderToStaticMarkup(createElement(StatsBar, { stats }));
    setLang('ko');
    const ko = draw();
    expect([ko.includes('승률'), ko.includes('실현 손익'), ko.includes('Win rate')]).toEqual([true, true, false]);
    setLang('en');
    const en = draw();
    expect([en.includes('Win rate'), en.includes('Realised P&amp;L'), en.includes('승률')]).toEqual([true, true, false]);
  });
  describe('texts of the server', () => {
    // a small pack of its own, so that the cases do not depend on what the Korean one says
    const pack = { name: 'x', text: { 'Not accepted: {why}': 'NEIN: {why}' }, server: {
      'no price': 'PREIS FEHLT', stopped: 'STEHT', 'config off': 'AUS', 'close above its {1}-bar average': 'UEBER SCHNITT {1}',
      '{1} — {2} of {3} conditions met, not entering (missing: {4})': '{1}: es fehlt {4} ({2}/{3})', '{1} held, {2}': '{2} / {1} gehalten', '{1} held, {2} left': 'REST {2} VON {1}', 'waiting {1} s': 'WARTET {1} s', 'no seat: {1}': 'KEIN PLATZ: {1}',
    } };
    beforeAll(() => { LOCALES.xx = pack; });
    afterAll(() => { delete LOCALES.xx; setNames({}); });
    beforeEach(() => { setNames({ 'Trend star': { xx: 'STERN' }, 'Trend star two': { xx: 'STERN 2' }, Nameless: {} }); setLang('xx'); });

    it('hands everything back untouched in English', () => {
      setLang('en');
      expect(['no price', 'Trend star — stopped', null, undefined, 3].map(srv)).toEqual(['no price', 'Trend star — stopped', null, undefined, 3]);
    });
    it('exact texts, and what is no text', () => {
      expect(['no price', '', null, undefined, 3, '12.5 %'].map(srv)).toEqual(['PREIS FEHLT', '', null, undefined, 3, '12.5 %']);
    });
    it('patterns: slots in another order, slot values translated in turn, the most specific first', () => {
      expect(srv('Trend star BTC 1D — 0 of 1 conditions met, not entering (missing: close above its 100-bar average)')).toBe('STERN BTC 1D: es fehlt UEBER SCHNITT 100 (0/1)');
      expect(srv('2 held, stopped')).toBe('STEHT / 2 gehalten');
      expect(srv('2 held, 5 left')).toBe('REST 5 VON 2');      // '{1} held, {2}' fits too
      expect(srv('waiting 3 s')).toBe('WARTET 3 s');
      expect(srv('still waiting 3 s')).toBe('still waiting 3 s');      // the whole text or nothing
      expect(srv('waiting {2} s')).toBe('WARTET {2} s');      // a value that looks like a slot stays a value
    });
    it('pieces joined by the server, each on its own; what the pack lacks stays English', () => {
      expect(srv('Trend star ETH: no price · waiting 9 s · brand new words')).toBe('STERN ETH: PREIS FEHLT · WARTET 9 s · brand new words');
      expect(srv('stopped — no price\nstopped')).toBe('STEHT — PREIS FEHLT\nSTEHT');
      expect(srv('no seat: Trend star, no seat: b')).toBe('KEIN PLATZ: STERN, KEIN PLATZ: b');      // a list is cut at its commas first
      expect(srv('toString')).toBe('toString');
    });
    it('strategy names: the longest first, whole words only, none without a name in this language', () => {
      expect(['Trend star two BTC', 'Trend star', 'Trend stars', 'Nameless'].map(srv)).toEqual(['STERN 2 BTC', 'STERN', 'Trend stars', 'Nameless']);
      setNames({ 'Trend star': { xx: 'NEU' } });
      expect(srv('Trend star')).toBe('NEU');      // names that came later replace what was said before
    });
    it('a text of the server inside a text of the screen', () => {
      expect([t('Not accepted: {why}', { why: 'no price' }), t('No such entry {why}', { why: 'no price' }), t('{n}', { n: 3 })]).toEqual(['NEIN: PREIS FEHLT', 'No such entry PREIS FEHLT', '3']);
    });
    it('follows the switch back and forth', () => {
      setLang('ko'); expect(srv('no price')).toBe('no price');
      setLang('en'); expect(srv('no price')).toBe('no price');
      setLang('xx'); expect(srv('no price')).toBe('PREIS FEHLT');
    });
    it('a 20 kB log is no trouble', () => {
      const at = performance.now();
      for (const s of ['x held, '.repeat(2500), '('.repeat(20_000) + 'a', 'stopped · '.repeat(2000), 'a: b, c — '.repeat(2000), 'waiting '.repeat(2500)]) expect(srv(s).length).toBeGreaterThan(10_000);
      expect(performance.now() - at).toBeLessThan(1000);
      for (let i = 0; i < 3000; i++) srv(`waiting ${i} s`);      // more different texts than are kept
      expect(srv('waiting 1 s')).toBe('WARTET 1 s');
    });
    it('every pack: a pattern has words of its own, no two slots touch, and the translation uses exactly its slots', () => {
      const slots = (s: string) => [...s.matchAll(/\{(\d+)\}/g)].map((m) => m[1]).sort();
      const wrong = (l: Record<string, string>) => Object.entries(l).filter(([en, to]) => {
        const own = en.replace(/\{\d+\}/g, ''), n = slots(en);
        return !to.trim() || (n.length > 0 && ((own.match(/[a-z]/gi) ?? []).length < 2 || own.replace(/\s/g, '').length < 4)) || /\}\{/.test(en) || new Set(n).size !== n.length || String([...new Set(slots(to))]) !== String(n);
      }).map(([en]) => en);
      expect(wrong({ '{1}: {2}': 'x {1} {2}', 'no {1}': '{1} x', 'gone {1}{2}': '{1}{2}', 'lost {1}': 'x', 'lost {2}': '{2}{2}', plain: ' ' })).toEqual(['{1}: {2}', 'no {1}', 'gone {1}{2}', 'lost {1}', 'plain']);
      for (const [code, l] of Object.entries(LOCALES)) if (l !== pack) expect({ code, wrong: wrong(l.server ?? {}) }).toEqual({ code, wrong: [] });
      expect(Object.keys(LOCALES.ko.server!).length).toBeGreaterThan(500);
      for (const [path, m] of Object.entries(import.meta.glob<Record<string, string>>('../private/locales/*.ts', { eager: true, import: 'default' }))) expect(LOCALES[path.slice(path.lastIndexOf('/') + 1, -3)].server).toMatchObject(m);
    });
  });
  it('puts the saved language on the page when it opens (the chart axis reads it there)', async () => {
    kept['at.lang'] = 'ko'; page.documentElement.lang = 'en'; vi.resetModules();
    expect([(await import('.')).getLang(), page.documentElement.lang]).toEqual(['ko', 'ko']);
    delete kept['at.lang'];
  });
  it('every locale covers every text the screens use, and holds nothing unused', () => {
    const keys = used();
    expect(keys.size).toBeGreaterThan(5);
    for (const [code, l] of Object.entries(LOCALES)) {
      if (code === 'en') continue;
      expect({ code, missing: [...keys].filter((k) => !(k in l.text)) }).toEqual({ code, missing: [] });
      expect({ code, unused: Object.keys(l.text).filter((k) => !keys.has(k)) }).toEqual({ code, unused: [] });
    }
  });
});
