/**
 * Screen text. The English sentence itself is the key, as in the menu's Board.
 * A locale file maps English → its language. Adding a language = adding src/i18n/locales/<code>.ts
 * (default export { name, text, server }); nothing else changes. An entry a locale lacks is shown in English.
 * `text`   = what the screens say, drawn with t().
 * `server` = what the server writes (reasons, errors, checks), always English on the wire: srv(value) where it is drawn. Variable parts are {1}, {2} …, in any order in the translation.
 */
import { useSyncExternalStore } from 'react';
import { store } from '../lib/storage';

export type Locale = { name: string; text: Record<string, string>; server?: Record<string, string> };

const code = (path: string) => path.slice(path.lastIndexOf('/') + 1, -3);
const files = import.meta.glob<{ default: Locale }>('./locales/*.ts', { eager: true });
export const LOCALES: Record<string, Locale> = { en: { name: 'English', text: {} } };
for (const [path, m] of Object.entries(files)) LOCALES[code(path)] = m.default;
// what only the private strategies write stays out of the public packs: src/private/locales/<code>.ts adds to `server` (absent in the public copy)
for (const [path, m] of Object.entries(import.meta.glob<{ default: Record<string, string> }>('../private/locales/*.ts', { eager: true }))) {
  const l = LOCALES[code(path)];
  l.server = { ...l.server, ...m.default };
}

const KEY = 'at.lang';
const saved = store.getItem(KEY);
let lang = saved && LOCALES[saved] ? saved : 'en';
if (typeof document !== 'undefined') document.documentElement.lang = lang;      // the chart's time axis reads it (dashboard/chart_view.js)
const subs = new Set<() => void>();

export const getLang = () => lang;
export function setLang(code: string) {
  if (!LOCALES[code]) throw new Error(`unknown language ${code}`);
  lang = code; table = null;
  store.setItem(KEY, code);
  document.documentElement.lang = code;
  subs.forEach((f) => f());
}
/** Re-renders the caller when the language changes. The app root keys its tree on this, so plain t() calls anywhere are redrawn. */
export function useLang() {
  return useSyncExternalStore((f) => { subs.add(f); return () => { subs.delete(f); }; }, getLang);
}

type Pattern = { parts: string[]; slots: string[]; to: string };
type Table = { exact: Map<string, string>; patterns: Pattern[]; names: RegExp | null; name: Record<string, string>; seen: Map<string, string> };
let table: Table | null = null;      // of the chosen language, built at the first server text
let strategies: Record<string, Record<string, string>> = {};
/** Strategy names from the server's registrations: English name → language code → name. */
export function setNames(n: Record<string, Record<string, string>>) { strategies = n; table = null; }

function build(): Table {
  const exact = new Map<string, string>(), patterns: Pattern[] = [];
  for (const [en, to] of Object.entries(LOCALES[lang].server ?? {})) {
    const p = en.split(/\{(\d+)\}/);      // literal, slot, literal, slot … literal
    if (p.length === 1) exact.set(en, to);
    else patterns.push({ parts: p.filter((_, i) => i % 2 === 0), slots: p.filter((_, i) => i % 2 === 1), to });
  }
  const weight = (p: Pattern) => p.parts.join('').length;
  patterns.sort((a, b) => weight(b) - weight(a));      // the most specific first
  const name = Object.fromEntries(Object.entries(strategies).map(([en, by]) => [en, by[lang]]).filter(([, own]) => own));
  const any = Object.keys(name).sort((a, b) => b.length - a.length).map((s) => s.replace(/[^\w\s]/g, '\\$&')).join('|');
  return { exact, patterns, name, names: any ? new RegExp(`(?<!\\w)(?:${any})(?!\\w)`, 'g') : null, seen: new Map() };
}
/** Slot values when the whole text has the pattern's shape, else null. Plain searches from left to right, no regular expression: a text can be a 20 kB log. */
function slotsOf(s: string, { parts }: Pattern): string[] | null {
  const n = parts.length - 1, end = s.length - parts[n].length, out: string[] = [];
  let at = parts[0].length;
  if (at > end || !s.startsWith(parts[0]) || !s.endsWith(parts[n])) return null;
  for (let i = 1; i < n; i++) {
    const j = s.indexOf(parts[i], at);
    if (j < 0 || j + parts[i].length > end) return null;
    out.push(s.slice(at, j)); at = j + parts[i].length;
  }
  return [...out, s.slice(at, end)];
}
const JOINTS = ['\n', ' · ', ' — ', ' | ', '; ', ', ', ': '];      // how the server joins pieces, the widest first ('no price: a, no price: b')
const DEEP = 8;      // slots in slots and pieces in pieces; deeper than any text of the server
function say(s: string, T: Table, deep: number): string {
  const whole = T.exact.get(s);
  if (whole !== undefined) return whole;
  if (deep > DEEP || !/[a-z]/i.test(s)) return s;
  for (const p of T.patterns) {
    const got = slotsOf(s, p);
    if (got) return p.to.replace(/\{(\d+)\}/g, (m, k: string) => { const i = p.slots.indexOf(k); return i < 0 ? m : say(got[i], T, deep + 1); });
  }
  const named = T.names ? s.replace(T.names, (en) => T.name[en]) : s;
  const joint = JOINTS.find((j) => named.includes(j));
  return joint ? named.split(joint).map((x) => say(x, T, deep + 1)).join(joint) : named;
}
/** A text of the server in the chosen language; what the pack does not know stays as it came. Only for drawing: codes, ids and comparisons keep the original. */
export function srv<T>(text: T): T | string {
  if (lang === 'en' || typeof text !== 'string') return text;
  const T = (table ??= build()), had = T.seen.get(text);
  if (had !== undefined) return had;
  const out = say(text, T, 0);
  if (T.seen.size >= 1000) T.seen.clear();      // texts with a clock in them are new every time
  if (text.length < 2000) T.seen.set(text, out);
  return out;
}

/** {name} slots in the text are filled from vars after translation; a text in a slot may come from the server (a cause, a name). A slot with no value is left as written. */
export function t(en: string, vars?: Record<string, string | number>) {
  const s = LOCALES[lang].text[en] ?? en;
  return vars ? s.replace(/\{(\w+)\}/g, (m, k: string) => (k in vars ? String(srv(vars[k])) : m)) : s;
}
/** Marks an English key written outside a render (a module-level label table) so the locale coverage test sees it; translate it with t() where it is drawn. */
export const msg = (s: string) => s;
