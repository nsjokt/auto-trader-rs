/**
 * Screen text. The English sentence itself is the key, as in the menu's Board.
 * A locale file maps English → its language. Adding a language = adding src/i18n/locales/<code>.ts
 * (default export { name, text }); nothing else changes. An entry a locale lacks is shown in English.
 * Text that comes from the server (errors, reasons, alerts) is always English and is not translated here.
 */
import { useSyncExternalStore } from 'react';
import { store } from '../lib/storage';

export type Locale = { name: string; text: Record<string, string> };

const files = import.meta.glob<{ default: Locale }>('./locales/*.ts', { eager: true });
export const LOCALES: Record<string, Locale> = { en: { name: 'English', text: {} } };
for (const [path, m] of Object.entries(files)) LOCALES[path.slice(path.lastIndexOf('/') + 1, -3)] = m.default;

const KEY = 'at.lang';
const saved = store.getItem(KEY);
let lang = saved && LOCALES[saved] ? saved : 'en';
if (typeof document !== 'undefined') document.documentElement.lang = lang;      // the chart's time axis reads it (dashboard/chart_view.js)
const subs = new Set<() => void>();

export const getLang = () => lang;
export function setLang(code: string) {
  if (!LOCALES[code]) throw new Error(`unknown language ${code}`);
  lang = code;
  store.setItem(KEY, code);
  document.documentElement.lang = code;
  subs.forEach((f) => f());
}
/** Re-renders the caller when the language changes. The app root keys its tree on this, so plain t() calls anywhere are redrawn. */
export function useLang() {
  return useSyncExternalStore((f) => { subs.add(f); return () => { subs.delete(f); }; }, getLang);
}
/** {name} slots in the text are filled from vars after translation. A slot with no value is left as written. */
export function t(en: string, vars?: Record<string, string | number>) {
  const s = LOCALES[lang].text[en] ?? en;
  return vars ? s.replace(/\{(\w+)\}/g, (m, k: string) => (k in vars ? String(vars[k]) : m)) : s;
}
/** Marks an English key written outside a render (a module-level label table) so the locale coverage test sees it; translate it with t() where it is drawn. */
export const msg = (s: string) => s;
