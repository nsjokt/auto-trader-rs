import { describe, expect, it } from 'vitest';
import { ctxGroups } from './tradeContext';

describe('trade context groups', () => {
  it('only cells with a value, fixed group order, % shown', () => {
    const g = ctxGroups({ vs_sma20_pct: 3.2, rsi14: 61.5, btc_vs_sma200_pct: -4, mfe_pct: 5, mae_pct: -2, realized_pct: 1,
      giveback_pct: 4, hold_hours: 30, path_complete: true, exit_reason: 'stop_loss', funding_usd: -1.2, fee_usd: 0.2, weekday: 2, hour_utc: 8, atr14_pct: null });
    expect(g.map(x => x.title)).toEqual(['Market at entry', 'Path while holding', 'Exit', 'Costs']);
    expect(g[0].rows).toContainEqual(['vs 20-day MA', '+3.2%']);
    expect(g[0].rows.find(r => r[0] === 'ATR(14)')).toBeUndefined();
    expect(g[0].rows).toContainEqual(['Entry weekday and hour', 'Wed 17h KST']);
    expect(g[1].rows).toContainEqual(['Max gain (MFE)', '+5%']);
    expect(g[3].rows).toContainEqual(['Funding', '−$1.20']);
    const z = ctxGroups({ mfe_pct: 0.004, mae_pct: -0.004, funding_usd: -0.004 }).flatMap(x => x.rows.map(r => r[1]));      // a shown number of 0 without a sign (sibling of Neon round 2 item 4)
    expect(z).toEqual(['0%', '0%', '$0.00']);
    expect(g[2].rows[0]).toEqual(['Exit reason', 'Stop']);      // in words, not the code value (stop_loss) as it is
  });
  it('incomplete path shown · KST weekday past midnight', () => {
    expect(ctxGroups({ path_complete: false, hold_hours: 5 })[0].rows).toContainEqual(['Path', 'No data up to the exit']);
    expect(ctxGroups({ weekday: 6, hour_utc: 20 })[0].rows).toContainEqual(['Entry weekday and hour', 'Mon 5h KST']);
  });
  it('the minus sign is − (rule 309)', () => {
    const g = ctxGroups({ btc_vs_sma200_pct: -4, mae_pct: -2, funding_usd: -1.2 });
    expect(g.flatMap(x => x.rows)).toEqual(expect.arrayContaining([['BTC vs 200-day MA', '−4%'], ['Max loss (MAE)', '−2%'], ['Funding', '−$1.20']]));
  });
});
