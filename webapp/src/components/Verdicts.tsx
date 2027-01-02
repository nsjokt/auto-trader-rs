// What `at-lab judge` said of the rules it measured. Read only: nothing here registers or starts one.
import { lazy, Suspense, useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { getVerdicts, type Axis, type Verdict } from '../api';
import { msg, srv, t } from '../i18n';

const VerdictTrades = lazy(() => import('./VerdictTrades'));      // the chart library only when a card is opened

/** Each check in plain words: what is asked, and why. The names are the tool's (rust/at-lab/src/checks.rs); its test looks here for every one of them. */
const ASKED: Record<string, [string, string]> = {
  'sample': [msg('Enough trades to judge'), msg('A few trades can look good by luck. Without enough of them nothing else is measured.')],
  'repeatable': [msg('Same input, same result'), msg('The test is run twice and must end with the same money.')],
  'no ruin': [msg('Never loses everything'), msg('On no symbol may the money reach zero, even at the highest cost.')],
  'slippage (0.4% round trip)': [msg('Still earns at higher costs'), msg('Real fills are a little worse than the price on the chart. Here each trade costs 0.2 points more than normal.')],
  'slippage (0.3% per side)': [msg('Still earns at much higher costs'), msg('The same with 0.4 points more than normal.')],
  'entering one bar late': [msg('Still earns when it is one bar late'), msg('A rule that only works at the perfect moment will not work in practice.')],
  'last two years (from the last exit)': [msg('Earned in its last two years of trading'), msg('An old success may be over.')],
  'last two years (from the end of the data)': [msg('Earned in the last two years of prices'), msg('A rule that has stopped trading does not count as recent success.')],
  'concentration (10%, at most 10 trades)': [msg('Earns without its best trades'), msg('The best tenth of the trades is taken out. If nothing is left, a few lucky ones made it all.')],
  'concentration (20 trades)': [msg('Earns without its 20 best trades'), msg('Missing only this one is a caution: a person looks and decides.')],
  'survivorship': [msg('Survives delisted coins'), msg('Coins that vanished are missing from the data. An average loss is added for one trade in twenty.')],
  'regime (years)': [msg('Earns in most years'), msg('At least seven years in ten must be winners, so that one kind of market does not carry it.')],
  'exchange consistency': [msg('Works on other exchanges too'), msg('The same rule on the same days elsewhere must also earn.')],
  'T1 share of the best year': [msg('No single year made most of it'), msg('Each year counts by its return on the money held when it began. The best year may bring at most half of them together.')],
  'T2 yearly return without that year': [msg('Beats a deposit without its best year'), msg('Without that year it must still earn more than 3% a year.')],
  'T3 losing years': [msg('Few losing years'), msg('At most one year in three may lose.')],
  'T4 worst month': [msg('No terrible month'), msg('The worst month may not lose 15% or more.')],
  'T5 losing months in a row': [msg('No long losing streak'), msg('More than six losing months in a row are hard to sit through.')],
  'T6 calendar years': [msg('Tested over enough years'), msg('With fewer than four years the checks by year and month are put on hold.')],
  'correlation with operation': [msg('Different from what already runs'), msg('A rule that wins and loses on the same days as a running strategy only makes the same bet bigger.')],
  'placebo': [msg('Better than chance'), msg('The same trades are placed at random times many times over. The rule must beat nearly all of them; the more versions were tried, the stricter this gets.')],
  'better than luck': [msg('Better than the luckiest of that many tries'), msg('Try enough useless rules and one of them looks good. This says how sure it is that the rule is better than that one, without what just holding the coins gave.')],
  'still alive': [msg('Still earned in its latest year'), msg('A rule whose time is over shows it there first. Only the last year seen here is asked, without what just holding the coins gave.')],
  'look-ahead': [msg('Does not see the future'), msg('The signal of every bar is worked out again without the bars after it.')],
  'fill assumptions': [msg('The stop is not too kind'), msg('A stop that always fills at its exact price is not real.')],
  'same as the paper engine': [msg('Paper trading would do the same'), msg('The program that trades on paper is run over the same history and must hold the same positions.')],
  'the closed last year': [msg('Earns in a year nobody had looked at'), msg('The last year of prices is kept closed and opened once, only when everything else has passed.')],
};
/** Numbers beside the verdict (rust/at-lab/src/overfit.rs): they decide nothing. */
const NOTED: Record<string, [string, string]> = {
  'the best parameter set is luck': [msg('Was the best setting only luck'), msg('The setting that was best in one half of the time is looked at in the other half. This is how often it is then among the worse ones: 50% is a coin toss.')],
  'the past typed in': [msg('Knows the past by heart'), msg('The rule is asked again with other prices and other dates. A rule about price moves decides the same. One that has a year, a month or a price typed in does not: fine if that is its idea, a warning if nobody meant it.')],
  'days instead of trades': [msg('On how many days it really traded'), msg('Many coins bought on one day are one event, not many trades. This counts the days and takes out the best two.')],
  'take-profit traded through': [msg('If touching the take-profit is not enough'), msg('The test pays a take-profit as soon as the price touches it. A real order is often filled only when the price goes past it.')],
  'conditions that were never true': [msg('Conditions that were never true'), msg('A condition that is never true keeps the rule from trading, or has no effect. Look here first when there are few trades or none.')],
};
const MARK = { fail: ['✗', 'down', msg('failed')], unknown: ['?', 'muted', msg('could not be told')], caution: ['!', 'warn', msg('a person decides')], pass: ['✓', 'up', msg('passed')] } as const;
const SAID = { fail: msg('Did not pass'), unknown: msg('Not decided'), caution: msg('A person decides'), pass: msg('Not refuted') } as const;
const ORDER = ['fail', 'unknown', 'caution', 'pass'] as const;

function Check({ a }: { a: Axis }) {
  const [name, why] = ASKED[a.name] ?? [a.name, ''], [sign, cls, word] = MARK[a.result];
  return (
    <li className="vcheck">
      <span className={cls} role="img" aria-label={t(word)}>{sign}</span>
      <div><b>{t(name)}</b>{why && <div className="muted">{t(why)}</div>}
        <div>{t('Measured')}: {srv(a.value)}</div><div className="muted">{t('Needed')}: {srv(a.rule)}</div></div>
    </li>);
}
function Card({ v }: { v: Verdict }) {
  const [open, setOpen] = useState(false);
  if ('error' in v) return <div className="vcard down"><span translate="no">{v.name}</span> — {srv(v.error)}</div>;
  const on = v.axes.filter(a => a.counts !== false), read = v.axes.filter(a => a.counts === false), of = (r: Axis['result']) => on.filter(a => a.result === r), good = of('pass');
  return (
    <details className="vcard" onToggle={e => { if (e.target === e.currentTarget) setOpen(e.currentTarget.open); }}>
      <summary><b translate="no">{v.name}</b> <span className={`badge ${v.verdict === 'fail' ? 'bad' : ''}`}>{t(SAID[v.verdict])}</span>
        <div className="muted"><span translate="no">{v.target.split('+').join(' ')} · {v.tf} · {v.venue}{v.set !== 'base' && ` · ${v.set}`}</span> {t(v.market === 'perp' ? 'perpetual' : v.market === 'equity' ? 'stock' : 'spot')} · {v.day}</div>
        <div>{t('{n} of {all} checks passed', { n: good.length, all: on.length })}{of('fail').length > 0 && ` · ${t('{n} failed', { n: of('fail').length })}`}</div>
        {v.in_use === false && <div className="warn">{t('By the set of checks "{name}", which is not the one in use: only to compare', { name: v.checks ?? '?' })}</div>}</summary>
      <div style={{ marginTop: 8 }} translate="no">{v.what}</div>
      <div className="muted" style={{ margin: '8px 0' }}>{t('Prices up to {day} were used', { day: v.seen_to })} · {t('versions tried for this idea so far: {n}', { n: v.tried })}</div>
      {v.trades ? open && <Suspense fallback={<div className="muted">{t('Loading…')}</div>}><VerdictTrades file={v.file} tf={v.tf} /></Suspense>
        : <div className="muted">{t('No trades were kept with this verdict. Run at-lab judge again to see them on a chart.')}</div>}
      <ul className="vlist">{ORDER.filter(r => r !== 'pass').flatMap(of).map(a => <Check key={a.name} a={a} />)}</ul>
      {good.length > 0 && <details><summary className="muted">{t('Show the {n} checks it passed', { n: good.length })}</summary><ul className="vlist">{good.map(a => <Check key={a.name} a={a} />)}</ul></details>}
      {read.length > 0 && <details><summary className="muted">{t('Show {n} more checks that do not decide', { n: read.length })}</summary><ul className="vlist">{read.map(a => <Check key={a.name} a={a} />)}</ul></details>}
      {!!v.notes?.length && <><div className="muted" style={{ marginTop: 8 }}>{t('For reading only — these do not decide')}</div>
        <ul className="vlist">{v.notes.map(n => { const [name, why] = NOTED[n.name] ?? [n.name, '']; return <li key={n.name} className="vcheck"><span className="muted" aria-hidden>·</span><div><b>{t(name)}</b>{why && <div className="muted">{t(why)}</div>}<div>{srv(n.value)}</div></div></li>; })}</ul></>}
    </details>);
}
export default function Verdicts() {
  const q = useQuery({ queryKey: ['verdicts'], queryFn: getVerdicts, refetchInterval: false }), l = q.data?.verdicts;
  return (
    <div className="panel">
      <b>{t('Tested strategy ideas')}</b>
      <div className="muted" style={{ marginTop: 4 }}>{t('Rules that were put through the tests, and what was found. Passing means "not refuted", not "makes money". Nothing here starts a trade.')}</div>
      {/* unreadable is not 'none' */}
      {q.isError ? <div className="down" style={{ marginTop: 8 }}>{t('Could not read the list — {why}', { why: (q.error as Error).message })}</div>
        : !l ? <div className="muted" style={{ marginTop: 8 }}>{t('Loading…')}</div>
        : l.length === 0 ? <div className="muted" style={{ marginTop: 8 }}>{t('Nothing has been tested yet')}</div>
        : l.map(v => <Card key={'error' in v ? v.name : v.file} v={v} />)}
    </div>);
}
