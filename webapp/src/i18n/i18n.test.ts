import { afterEach, describe, expect, it, vi } from 'vitest';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import type { Stats } from '../api';
import StatsBar from '../components/StatsBar';
import { named } from '../lib/strategy';
import { LOCALES, getLang, setLang, t } from '.';

const raw = import.meta.glob<string>(['../**/*.{ts,tsx}', '!../**/*.test.{ts,tsx}', '!./locales/*'], { query: '?raw', import: 'default', eager: true });
/** Every literal handed to t( … ), tr( … ) or msg( … ) in the screen code. */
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
  it('names a strategy in the chosen language when its registration has a name in it, and leaves the rest of the label', () => {
    const e = { group_label: 'Trend', about: { en: ['a', 'b', ''], ko: ['가', '나', '추세'] } as Record<string, [string, string, string?]> };
    const shown = () => [named('Trend BTC 1D', e), named('Trend', e), named('Trend BTC 1D', { ...e, about: { ko: ['가', '나'] } }), named('Trend BTC 1D', { ...e, about: null }), named('Retired engines')];
    expect(shown()).toEqual(['Trend BTC 1D', 'Trend', 'Trend BTC 1D', 'Trend BTC 1D', 'Retired engines']);
    setLang('ko');
    expect(shown()).toEqual(['추세 BTC 1D', '추세', 'Trend BTC 1D', 'Trend BTC 1D', '퇴역 엔진']);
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
