import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, expect, it, vi } from 'vitest';
import type { Gap } from '../api';
import { setLang } from '../i18n';
import parity from '../../../rust/at-jobs/src/parity.rs?raw';
import GapPanel, { CAUSES } from './GapPanel';

vi.stubGlobal('localStorage', { getItem: () => null, setItem: () => {} });
vi.stubGlobal('document', { documentElement: { lang: '' } });
const gap: Gap = { paper: 5, replay: 8, pairs: 4, whole: 0, at: '2026-12-31T04:14:57+00:00', since: '2026-11-21', stale: false, parts: { size: -0.5, entry: -3, exit: 0.001, rest: 0.499 } };
afterEach(() => setLang('en'));

it('the largest cause first, nothing for what is zero, and what is not explained always', () => {
  const h = renderToStaticMarkup(<GapPanel gap={gap} />), at = ['−$3.00', 'Entry price', 'Bought another amount', 'Not explained'].map(x => h.indexOf(x));
  expect(at.every(i => i >= 0), String(at)).toBe(true);
  expect(at).toEqual([...at].sort((a, b) => a - b));
  expect(h).not.toContain('Exit price');
  expect(renderToStaticMarkup(<GapPanel gap={{ ...gap, parts: { rest: 0 } }} />)).toContain('Not explained');
});
it('pairs that could not be split are counted, an old comparison says so, a failed read is no empty panel', () => {
  expect(renderToStaticMarkup(<GapPanel gap={{ ...gap, whole: 2, stale: true }} />)).toMatch(/has not run lately.*2 of 4 pairs/s);
  expect(renderToStaticMarkup(<GapPanel error="broken file" />)).toContain('broken file');
  expect(renderToStaticMarkup(<GapPanel />)).toBe('');
});
it('has words for every cause the server sends, in Korean too', () => {
  const parts = [...parity.match(/pub const PARTS[^=]*= \[(.*)\]/)![1].matchAll(/"(\w+)"/g)].map(m => m[1]);
  expect(parts.filter(k => k !== 'rest').sort()).toEqual(Object.keys(CAUSES).sort());
  setLang('ko');
  expect(renderToStaticMarkup(<GapPanel gap={gap} />)).toMatch(/진입가.*설명되지 않음/s);
});
