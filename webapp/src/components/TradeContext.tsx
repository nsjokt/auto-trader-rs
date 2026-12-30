// Trade context panel (12-10) — the selected trade's market at entry, holding path, exit, costs + engine state at entry. Same calculation as the backtest.
import { srv, t } from '../i18n';
import { useQuery } from '@tanstack/react-query';
import { bodyOf } from '../api';
import { ctxGroups } from '../lib/tradeContext';
import Lost from './Lost';

export default function TradeContext({ engine, openedAt, symbol }: { engine: string; openedAt: string; symbol: string }) {
  const q = useQuery({
    queryKey: ['tradectx', engine, openedAt, symbol],
    queryFn: async (): Promise<{ context: Record<string, unknown>; entry_state: Record<string, unknown> | null; market_error?: string; btc_error?: string; path_error?: string }> => {
      const r = await fetch(`/api/v2/trade_context?engine=${encodeURIComponent(engine)}&opened_at=${encodeURIComponent(openedAt)}&symbol=${encodeURIComponent(symbol)}`);
      const d = await bodyOf(r);
      if (!r.ok) throw new Error(r.status === 404 ? '404' : d.error ?? String(r.status));
      return d;
    },
    refetchInterval: false, staleTime: Infinity, retry: false,
  });
  if (q.isLoading) return <div className="panel muted">{t('Computing trade context…')}</div>;
  // a missing trade (404) and an unreadable one (500, connection failure) are not worded the same (12-24 review round 3 P7)
  const why = (q.error as Error | null)?.message;
  if (q.isError || !q.data) return why === '404' ? <div className="panel muted">{t('No trade context (this trade was not found in the ledger)')}</div>
    : <div className="panel down">{t('Could not read the trade context')} — {srv(why) ?? t('empty response')}</div>;
  const groups = ctxGroups(q.data.context);
  const es = q.data.entry_state;
  return (
    <div className="panel">
      <b>{t('Trade context')}</b> <span className="muted">· {t('based on daily bars closed before entry · same calculation as the backtest (synced data, so it may differ slightly from the live values at the time)')}</span>
      <Lost what={t('Market at entry')} why={q.data.market_error} /><Lost what={t('Bitcoin comparison')} why={q.data.btc_error} /><Lost what={t('Path while holding')} why={q.data.path_error} />
      <div className="ctxgrid">
        {groups.map(g => (
          <div key={g.title}><div className="muted">{g.title}</div>
            {g.rows.map(([k, v]) => <div key={k} className="ctxrow"><span>{k}</span><b>{v}</b></div>)}</div>))}
        <div><div className="muted">{t('Engine state at entry')}</div>
          {es ? Object.entries(es).map(([k, v]) => (
            <div key={k} className="ctxrow"><span>{k}</span><b>{typeof v === 'number' ? +v.toPrecision(6) : String(v)}</b></div>))
            : <div className="muted">{t('No record (trade before 12-10)')}</div>}</div>
      </div>
    </div>
  );
}
