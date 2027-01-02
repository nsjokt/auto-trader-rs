// Task 3 response keys as they are (dashboard/v2_router.py).
import { msg, t } from './i18n';
export type Period = '7d' | '30d' | '90d' | 'since_isolation' | 'all';
export const PERIODS: { v: Period; label: string }[] = [
  { v: '7d', label: msg('7d') }, { v: '30d', label: msg('30d') }, { v: '90d', label: msg('90d') },
  { v: 'since_isolation', label: msg('Since isolation') }, { v: 'all', label: msg('All') },
];

export interface Stats {
  n: number; pnl_usd: number | null; wins: number; winrate: number | null;
  avg_pnl_usd: number | null; worst_pnl_usd: number | null;
  avg_pct: number | null;          // average % per trade (P&L ÷ trade size)
  alloc_usd: number | null;        // allocated capital (sum of wallet need_usd, stocks = starting capital)
  pnl_pct: number | null;          // period P&L ÷ allocated capital
}
export interface Engine {
  engine: string; label: string; group: string; group_label: string;
  about?: Record<string, [string, string, string?]> | null;   // the strategy registration's description per language (null = not a registered strategy)
  terms?: string[];        // glossary words the description uses
  status: 'active' | 'paused' | 'off'; parity_badge: string; open: number; stats: Stats;
  controllable: boolean;   // stock engines = false (they do not read the pause switch)
  error?: string;          // ledger or wallet unreadable — stats blank, open is unknown, not 0
}
export interface Extra { key: string; label: string; n: number; pnl_usd: number; engines: { engine: string; n: number; pnl_usd: number }[] }
export interface Summary {
  account: { pnl_usd: number | null; pnl_pct: number | null };                                  // coin account = coin engines in the list + extras
  equity: { pnl_usd: number | null; alloc_usd: number | null; pnl_pct: number | null } | null;         // stock wallet (separate capital)
  extras: Extra[]; pre_isolation: boolean;
  exposure?: Exposure | null;                                                             // open position exposure (entry amount in dollars, read only)
}
export interface ExposureBucket { asset_class: string; currency: string; long_usd: number; short_usd: number; net_usd: number; n: number; hedge_n: number }
export interface Exposure { buckets: ExposureBucket[]; unknown: { n: number; size_usd: number }; basis: string }
/** *_error = why only that part was unreadable (absent when all was read). The other fields are correct values. */
export interface EngineList { period: Period; capital_usd: number | null; engines: Engine[]; summary?: Summary; capital_error?: string; alloc_error?: string; parity_error?: string }
export interface Position {
  position_id: string; symbol: string; side: 'long' | 'short' | '?'; size_usd: number | null;
  opened_at: string | null; entry_price: number | null; sl_price: number | null; tp_price: number | null;
  last_price: number | null; unrealized_pct: number | null; unrealized_usd: number | null;
  error?: string; price_error?: string;
}
export interface Trade {
  opened_at: string; closed_at: string; symbol: string; side: 'long' | 'short' | '?';
  size_usd: number | null; pnl_usd: number | null; entry_price: number | null;
  exit_price: number | null; reason: string | null; pnl_pct: number | null;
}
export interface EngineDetail {
  engine: string; label: string; exchange: string; tf: string; stats: Stats;
  hedge?: boolean;                            // buys the gap between two markets — no price P&L per leg (server: registration legs)
  positions: Position[]; trades: Trade[]; symbols: string[]; as_of: string;
  backtest: Record<string, unknown> | null;   // that engine's row in the settlement snapshot (operating engine replay)
  judge: Judge | null;                        // LLM decision engines only (virtual ledger — outside the DB trades)
  alloc_error?: string; backtest_error?: string;
  gap?: Gap; gap_error?: string;              // paper against the replay (coin strategies)
}
/** Dollars; parts add up to paper − replay. whole = pairs that could not be split (counted in parts.rest). */
export interface Gap { paper: number; replay: number; pairs: number; whole: number; parts: Record<string, number>; at: string; since: string; stale: boolean }
export interface Judge {
  open: { coin: string; side: string; mode: string; confidence: number | null; entry_at: string; entry_px: number; reason: string }[];
  exits: { coin: string; side: string; mode: string; entry_at: string; exit_at: string; exit_reason: string | null; pnl_usd: number; reason: string }[];
  last: { cycle: string | null; status: string | null; llm: string | null; decisions: Record<string, { direction?: string; mode?: string; confidence?: number; reason?: string }>; failures: Record<string, unknown> };
  n90: number; pnl90: number; winrate90: number | null; fresh: boolean;
  chart: { strat: string; coin: string; ex: string };
  pending: { for: string | null; entries: { coin: string; side: string; mode: string | null; confidence: number | null; reason: string }[] } | null;
  viz?: JudgeViz;
}
/** 12-11 visualisation data (dashboard/judge_viz.py). bars = [sec, open, high, low, close]. */
export interface JudgeCard {
  coin: string; status: 'open' | 'pending' | 'exit'; side: 'long' | 'short'; mode: string | null; confidence: number | null; reason: string;
  bars: [number, number, number, number, number][]; for?: string | null; pct?: number | null; pnl_usd?: number; next?: string;
  entry?: { t: number; px: number }; exit?: { t: number; px: number; reason: string | null };
}
export interface JudgeViz {
  bar_tf: '4h' | '1d' | null;
  equity: { cycle: string; realized: number | null; unrealized: number | null; total: number | null }[];      // null = that cycle's value is unknown
  map: { cycles: string[]; coins: string[]; cells: Record<string, Record<string, { d: string; c: number | null }>>; marks: Record<string, Record<string, 'entry' | 'exit'>> };
  cards: JudgeCard[];
}
/** The data one decision saw at the time — from stored snapshots only (rust/at-web/src/calc/judge.rs seen). null = a value that cycle did not have. */
export interface SeenInd { rsi: number | null; macd_hist: number | null; atr_pct: number | null; ema20_pct: number | null; ema50_pct: number | null; supertrend: 'up' | 'down' | 'unset' | null }
export interface SeenFrame { tf: '4h' | '1d' | '1w'; bars: [number, number, number, number, number][]; error?: string; ind?: SeenInd; ind_error?: string }
export interface Seen {
  coin: string; shown: boolean; asof: string | null; failure: string | null; also: string[]; frames: SeenFrame[];
  decision: { direction: string | null; mode: string | null; confidence: number | null; reason: string | null } | null;
  news: { source: string | null; title: string | null; published: string | null }[] | null; missing: [string, string][] | null;
  funding?: number | null; oi?: number | null; long_short?: number | null; fear_greed?: { value: number; label: string | null } | null;      // coin
  macro?: [string, number | null][]; next_earnings?: string | null;                                                                        // US stocks
}
export interface Candle { t: number; o: number; h: number; l: number; c: number; v: number }

export class NotFound extends Error {}

/** The reply body. A 'success' with a broken body is a failure — passed on as empty it would be drawn as 'none'. A failure reply may have no body (the caller reports by status). */
// eslint-disable-next-line @typescript-eslint/no-explicit-any
export async function bodyOf(r: Response): Promise<any> {
  let b = null;
  try { b = await r.json(); } catch { b = null; }      // broken = as good as null: a failure on the next line when the reply says success
  if (b == null && r.ok) throw new Error(t('Could not read the server reply'));
  return b ?? {};
}
async function get<T>(url: string): Promise<T> {
  const r = await fetch(url);
  const d = await bodyOf(r);
  if (r.status === 404) throw new NotFound(d.error ?? url);
  if (!r.ok) throw new Error(d.error ?? `${r.status} ${url}`);
  return d;
}

export interface BtTrade { opened_at: string; closed_at: string; symbol: string; side: string | null; pnl_usd: number; reason: string | null }
export interface BtDetail { engine: string; n: number; pnl_usd: number; max_dd_usd: number; curve: { t: string; v: number; dd: number }[];
  monthly: Record<string, number>; trades: BtTrade[] }
export const getBacktest = (engine: string) => get<{ engine: string; detail: BtDetail | null }>(`/api/v2/engines/${encodeURIComponent(engine)}/backtest`);
export interface PineRow { error?: string; script: string; tag: string; file: string; coin: string; interval: string; market: string; made_at: string;
  reject: string[]; n: number | null; pnl_usd: number | null }
export interface PineDoc { script: string; coin: string; interval: string; market: string; start: string; end: string; size_usd: number; made_at: string;
  reject: string[]; check: Record<string, number>; detail: BtDetail | null; open: { opened_at: string; size_usd: number }[] | null }
export interface PineWatch { script: string; coin: string; interval: string; market: string }
export interface PineAlertLog { key: string; bar_ms: number; lines: string[]; at: string }
export interface Axis { name: string; value: string; rule: string; result: 'pass' | 'caution' | 'fail' | 'unknown'; /** false = measured for reading, it decides nothing; verdicts from before 2027-01-02 do not say, there every check decided */ counts?: boolean }
/** One judgement of `at-lab judge`; a file the server could not read has only its name and the reason. */
export type Verdict = { name: string; error: string } | { name: string; what: string; set: string; venue: string; market: string; target: string; tf: string; day: string; verdict: Axis['result']; seen_to: string; tried: number; file: string; trades?: boolean; /** the set of checks that decided, and whether it is the one in use (config/judge.yaml) */ checks?: string; in_use?: boolean; axes: Axis[]; notes?: { name: string; value: string; rule: string }[] };
/** The bars a rule was tested on and the trades it made there (times in seconds, pct = after costs). bars = [time, open, high, low, close]. */
export interface Drawn { symbol: string; bars: [number, number, number, number, number][]; trades: { side: number; opened: number; closed: number; entry: number; exit: number; pct: number; reason: string }[] }
export const getVerdictTrades = (file: string) => get<Drawn[]>(`/api/v2/verdicts/${encodeURIComponent(file)}/trades`);
export const getVerdicts = () => get<{ verdicts: Verdict[] }>('/api/v2/verdicts');
export const getPineList = () => get<{ results: PineRow[]; watch: PineWatch[]; alert_log: PineAlertLog[] }>('/api/v2/pine');
export const getPine = (s: string, t: string) => get<PineDoc>(`/api/v2/pine/${encodeURIComponent(s)}/${encodeURIComponent(t)}`);
export const getEngines = (period: Period) => get<EngineList>(`/api/v2/engines?period=${period}`);
/** Strategy names: as the server writes them → language code → name. */
export const getNames = () => get<Record<string, Record<string, string>>>('/api/v2/names');
export const getEngine = (engine: string, period: Period) =>
  get<EngineDetail>(`/api/v2/engines/${encodeURIComponent(engine)}?period=${period}`);
export const getSeen = (book: string, cycle: string, coin: string) => get<Seen>(`/api/v2/judge/${encodeURIComponent(book)}?${new URLSearchParams({ cycle, coin })}`);
export const getCandles = (engine: string, symbol: string, beforeMs?: number) =>
  get<{ tf: string; exchange: string; candles: Candle[] }>(
    `/api/v2/candles?engine=${encodeURIComponent(engine)}&symbol=${encodeURIComponent(symbol)}` +
      (beforeMs ? `&before_ms=${beforeMs}` : ''));

export const TOKEN_KEY = 'at_control_token';
export async function controlEngine(engine: string, act: 'pause' | 'resume', token: string) {
  const r = await fetch(`/api/v2/engines/${encodeURIComponent(engine)}/${act}`, {
    method: 'POST', headers: token ? { Authorization: `Bearer ${token}` } : {},
  });
  return { status: r.status, body: await bodyOf(r) };
}

export const getOps = () => get<import('./lib/ops').Ops>('/api/v2/ops');

export interface EquityPoint { at: string; capital: number | null; unrealized: number | null; equity: number | null; reason: string }
export interface EquityMetrics { days: number; total_return_pct: number | null; max_drawdown_pct: number | null;
  sharpe: number | null; sortino: number | null; cagr_pct: number | null }
export const getEquity = (engine = 'TOTAL') =>
  get<{ series: EquityPoint[]; metrics: EquityMetrics }>(
    `/api/equity/snapshots?engine=${encodeURIComponent(engine)}`);
