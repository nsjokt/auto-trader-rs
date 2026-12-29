// The chart screen's server calls in one place (12-18 public cleanup: addresses are not scattered through screen code).
// To attach another backend, change only this file's implementation or override parts with setChartData — the screens (ChartPage·useExtras·SplitView) stay as they are.
/* eslint-disable @typescript-eslint/no-explicit-any */
import { bodyOf } from '../api';
import { t } from '../i18n';
const E = encodeURIComponent;
/** Failures come back as { error } — every caller checks that field (okOrThrow). A failed answer with no reason is not passed on as empty data either. */
const get = async (u: string, init?: RequestInit): Promise<any> => {
  const r = await fetch(u, init), d = await bodyOf(r);
  return r.ok || d.error ? d : { error: t('Server answered {status}', { status: r.status }) };
};

export interface ChartData {
  chartViewUrl: string;            // drawing module (window.ChartView)
  computeUrl: string;              // indicator computation (POST {candles, indicators})
  drawUrl: string;                 // drawing save (when drawSync is on)
  strategies(): Promise<any>;
  symbols(): Promise<any>;
  candles(coin: string, interval: string, ex: string): Promise<any>;                       // bars in normal mode
  stratCandles(strat: string, coin: string, ex: string, interval?: string, limit?: number): Promise<any>;
  history(strat: string, coin: string, ex: string, beforeMs: number, interval?: string): Promise<any>;
  split(strat: string, coin: string, beforeMs?: number): Promise<any>;
  trades(strat: string, coin: string, limit: number): Promise<any>;
  liveState(strat: string, coin: string): Promise<any>;
  positions(): Promise<any>;
  quotes(coins: string[], ex: string): Promise<any>;
  alerts(coin: string, ex: string): Promise<any>;
  addAlert(coin: string, ex: string, price: number, dir: string): Promise<any>;
  delAlert(id: string): Promise<any>;
  backtest(strat: string, coin: string): Promise<any>;
  magnify(coin: string, barTime: string | number, b: { o: number; h: number; l: number; c: number }, interval: string): Promise<any>;
}

const tfq = (iv?: string) => (iv ? `&interval=${iv}` : '');

export const httpChartData = (base = ''): ChartData => ({
  chartViewUrl: `${base}/chart_view.js`,
  computeUrl: `${base}/api/indicators/compute`,
  drawUrl: `${base}/api/tv/drawings`,
  strategies: () => get(`${base}/api/live/strategies`),
  symbols: () => get(`${base}/api/tv/symbols`),
  candles: (coin, interval, ex) => get(`${base}/api/tv/candles?coin=${E(coin)}&interval=${interval}&exchange=${ex}`),
  stratCandles: (strat, coin, ex, interval, limit = 500) => get(`${base}/api/live/${strat}/${coin}?limit=${limit}&exchange=${ex}${tfq(interval)}`),
  history: (strat, coin, ex, beforeMs, interval) => get(`${base}/api/live/${strat}/${coin}/history?before_ms=${beforeMs}&limit=1000&exchange=${ex}${tfq(interval)}`),
  split: (strat, coin, beforeMs) => get(`${base}/api/live_split/${strat}/${coin}?limit=1000${beforeMs != null ? `&before_ms=${beforeMs}` : ''}`),
  trades: (strat, coin, limit) => get(`${base}/api/bot/trades?strategy=${E(strat)}&coin=${E(coin)}&limit=${limit}`),
  liveState: (strat, coin) => get(`${base}/api/bot/live_state/${E(strat)}/${E(coin)}`),
  positions: () => get(`${base}/api/tv/positions`),
  quotes: (coins, ex) => get(`${base}/api/tv/quotes?coins=${E(coins.join(','))}&exchange=${ex}`),
  alerts: (coin, ex) => get(`${base}/api/price_alerts?coin=${E(coin)}&exchange=${ex}`),
  addAlert: (coin, ex, price, dir) => get(`${base}/api/price_alert?coin=${E(coin)}&exchange=${ex}&price=${price}&dir=${dir}`, { method: 'POST' }),
  delAlert: id => get(`${base}/api/price_alert/${E(id)}`, { method: 'DELETE' }),
  backtest: (strat, coin) => get(`${base}/api/backtest_replay?strategy=${E(strat)}&coin=${E(coin)}&with_candles=true`),
  magnify: (coin, barTime, b, interval) => get(`${base}/api/magnify?coin=${E(coin)}&bar_time=${E(barTime)}&o=${b.o}&h=${b.h}&l=${b.l}&c=${b.c}&interval=${E(interval)}`),
});

export let chartData: ChartData = httpChartData();
export const setChartData = (d: Partial<ChartData>) => { chartData = { ...chartData, ...d }; };
