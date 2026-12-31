import { getLang, msg, srv, t } from '../i18n';
import type { TermKey } from '../components/Term';

/** A strategy's description as the server's engine list sends it (from the strategy's registration): language code → [one line for the list, a few sentences for its page, the strategy's name (screens take names from /api/v2/names)]. */
export type About = Record<string, [string, string, string?]>;
const JUDGE: [string, string] = [msg('An AI model decides — virtual ledger only'),
  msg('A language model (LLM) reads market data each cycle and decides long, short or nothing. It is for observation: its calls go into a virtual ledger and no order is sent.')];
/** Families that are not registered strategies (the judgement ledgers) are described here, keyed by the engine list's `group`. */
const OWN: Record<string, [string, string]> = { live_judge: JUDGE, live_judge_us: JUDGE, live_judge_pos: JUDGE, live_judge_sns: JUDGE };
const NONE: [string, string] = [msg('No description yet'), msg('There is no description for this strategy yet. Its entry conditions and results below show what it does.')];
const has = (o: object, k: string) => Object.prototype.hasOwnProperty.call(o, k);      // hasOwn: a key named like 'toString' is not an entry

/** given = the server's description (the screen language, else English). known = false → the neutral fallback (a new strategy family nobody has described yet). */
export function about(group: string | null | undefined, given?: About | null): { short: string; long: string; known: boolean } {
  const lang = getLang();
  const s = given && (has(given, lang) ? given[lang] : has(given, 'en') ? given.en : null);
  if (s) return { short: srv(s[0]), long: srv(s[1]), known: true };
  const a = group && has(OWN, group) ? OWN[group] : group?.startsWith('live_judge_') ? JUDGE : NONE;
  return { short: t(a[0]), long: t(a[1]), known: a !== NONE };
}

/** Glossary words a description uses (the server's `terms`) → shown with a ? under it. A word this screen has no glossary entry for is left out — there is nothing to explain it with. */
const TERMS: Partial<Record<TermKey, string>> = { kimp: msg('Kimp'), hedge: msg('Hedge'), perp: msg('Perpetual') };
export const words = (terms: string[] | null | undefined): [TermKey, string][] => (terms ?? []).filter((k): k is TermKey => has(TERMS, k)).map((k) => [k, TERMS[k] as string]);
