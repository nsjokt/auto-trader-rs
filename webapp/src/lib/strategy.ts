import { getLang, msg, t } from '../i18n';
import type { TermKey } from '../components/Term';

/** A strategy's description as the server's engine list sends it (from the strategy's registration): language code → [one line for the list, a few sentences for its page, the strategy's name ("" or none = as the server writes it)]. */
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
  if (s) return { short: s[0], long: s[1], known: true };
  const a = group && has(OWN, group) ? OWN[group] : NONE;
  return { short: t(a[0]), long: t(a[1]), known: a !== NONE };
}

/** Names the server gives in English for what has no registration: the judgement ledgers, the rows outside the list. */
[msg('LLM live decisions (observation)'), msg('LLM live decisions — US stocks (observation)'), msg('LLM live decisions — with position data (observation)'), msg('LLM live decisions — with Bluesky posts (observation)'), msg('Virtual interest (idle cash)'), msg('Retired engines')];
/** An engine or group name on this screen: `text` as the server wrote it, with the strategy's English name (`e.group_label`) swapped for its name in the screen's language when the registration has one. */
export function named(text: string, e?: { group_label: string; about?: About | null }): string {
  const own = e?.about && has(e.about, getLang()) ? e.about[getLang()][2] : '';
  return own ? text.replace(e!.group_label, () => own) : t(text);
}

/** Glossary words a description uses (the server's `terms`) → shown with a ? under it. A word this screen has no glossary entry for is left out — there is nothing to explain it with. */
const TERMS: Partial<Record<TermKey, string>> = { kimp: msg('Kimp'), hedge: msg('Hedge'), perp: msg('Perpetual') };
export const words = (terms: string[] | null | undefined): [TermKey, string][] => (terms ?? []).filter((k): k is TermKey => has(TERMS, k)).map((k) => [k, TERMS[k] as string]);
