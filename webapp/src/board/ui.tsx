import { createContext, useContext, useEffect, useMemo, useState, type ReactNode } from 'react';
import { store } from '../lib/storage';
import { keepPreviousData, useQuery } from '@tanstack/react-query';
import { bodyOf } from '../api';
import { ageText } from './lib';
import { srv, t } from '../i18n';
import { fit, loadPick, PICK_KEY, type Pick, type Universe } from './pick';

type Q = Record<string, string>;
export async function getPanel<T>(name: string, q?: Q): Promise<T> {
  const r = await fetch(`/api/v2/board/${name}${q && Object.keys(q).length ? `?${new URLSearchParams(q)}` : ''}`);
  const d = await bodyOf(r);
  if (!r.ok) throw new Error(d.error ?? `${r.status}`);
  return d as T;
}
/** q = values picked on screen (symbol, interval, lists). When a pick changes, the previous value stays dimmed until the new one arrives (isPlaceholderData). */
export const usePanel = <T,>(name: string, every = 15_000, q?: Q) => useQuery({
  queryKey: q && Object.keys(q).length ? ['board', name, q] : ['board', name], queryFn: () => getPanel<T>(name, q), refetchInterval: every, placeholderData: keepPreviousData,
});

// ── What the user picked (symbol, bar interval, lists, hidden panels) — saved on this device ──
interface PickCtx { pick: Pick; set: (d: Partial<Pick>) => void; uni: Universe | undefined }
const Ctx = createContext<PickCtx | null>(null);
export function PickProvider({ children }: { children: ReactNode }) {
  const [saved, setSaved] = useState(() => loadPick(store.getItem(PICK_KEY)));
  // if the list has not arrived yet, retry in 10 seconds rather than 5 minutes — until then the only choice is the current value (12-24 review L2)
  const uni = useQuery({ queryKey: ['board', 'universe'], queryFn: () => getPanel<Universe>('universe'), refetchInterval: q => (q.state.data ? 300_000 : 10_000) }).data;
  useEffect(() => store.setItem(PICK_KEY, JSON.stringify(saved)), [saved]);
  const v = useMemo<PickCtx>(() => ({ pick: uni ? fit(saved, uni) : saved, set: d => setSaved(p => ({ ...p, ...d })), uni }), [saved, uni]);
  return <Ctx.Provider value={v}>{children}</Ctx.Provider>;
}
export const usePick = () => useContext(Ctx)!;

export const BLUE = '#4c8dff', CYAN = '#27c4ee', VIOLET = '#a78bfa', GREEN = '#2fd08f', AMBER = '#ffb435', RED = '#ff5d66', MUTE = '#8793a5', INK = '#e3e9f2';

/** Shows the age of a value received long ago (recounted every second) — the screen shows whether a self-refreshing panel has stalled. Reference = when this screen last received it. */
export function Age({ at, every }: { at: number; every: number }) {
  const [now, setNow] = useState(Date.now);
  useEffect(() => { const h = setInterval(() => setNow(Date.now()), 1000); return () => clearInterval(h); }, []);
  return at && now - at > Math.max(10_000, every * 3) ? <span className="warn">{t('value from {age}', { age: ageText(new Date(at).toISOString(), now) })} · </span> : null;
}

/** A query that failed without ever succeeding for the current pick — while it refetches it goes back to 'loading' (the previous symbol's dimmed value), so it must not alternate with the error (12-24 review L5). The failure count belongs to that key and does not reset to 0 on success. */
export const neverGot = (r: { errorUpdateCount: number; data: unknown; isPlaceholderData: boolean }) => r.errorUpdateCount > 0 && (r.data === undefined || r.isPlaceholderData);

/** One panel. If its data fails, the panel states the reason and keeps any value received before. */
export function Card<T>({ w, rows, k, title, sub, panel, every = 15_000, q, tools, children }:
  { w: number; rows?: number; k: string; title: ReactNode; sub?: ReactNode; panel: string; every?: number; q?: Q; tools?: ReactNode; children: (d: T) => ReactNode }) {
  const r = usePanel<T>(panel, every, q), dead = neverGot(r);
  return (
    <section className={`c${r.isPlaceholderData && !dead ? ' wait' : ''}`} data-panel={panel} style={{ gridColumn: `span ${w}`, gridRow: rows ? `span ${rows}` : undefined, ['--k' as string]: k }}>
      <h2><span>{title}</span><small><Age at={r.dataUpdatedAt} every={every} />{r.isError && r.data ? <span className="warn">{t('Refresh failed, previous value')}</span> : sub}{tools}</small></h2>
      {r.data && !dead ? children(r.data) : <div className={r.isError || dead ? 'bad' : 'm'}>{r.isError ? `${t('Could not load')}: ${srv((r.error as Error).message)}` : dead ? t('Could not load — retrying…') : t('Loading…')}</div>}
    </section>
  );
}
export const Row = ({ a, b, bar, cls }: { a: ReactNode; b: ReactNode; bar?: number | null; cls?: string }) => (
  <div className="r"><span>{a}</span><span className={`n ${cls ?? ''}`}>{b}</span>{bar != null && <div className="b"><i style={{ width: `${Math.max(0, Math.min(100, bar))}%` }} /></div>}</div>
);
