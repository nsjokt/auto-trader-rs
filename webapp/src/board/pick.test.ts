import { describe, expect, it } from 'vitest';
import { DEFAULT, fit, loadPick, marketQuery, tfKo, tfSec, venueKo, type Universe } from './pick';

const U: Universe = { coins: ['ADA', 'BTC', 'ETH', 'SOL', 'XRP'], okx: ['ETH', 'SOL'], tfs: ['5m', '2h', '1d'], watch: ['BTC', 'SOL'], heat: ['BTC'] };

describe('what is picked on the Board', () => {
  it('a first visit or a broken saved value gives the defaults', () => {
    expect(loadPick(null)).toEqual(DEFAULT);
    expect(loadPick('{oops')).toEqual(DEFAULT);
    expect(loadPick('"SOL"')).toEqual(DEFAULT);
    expect(loadPick('null')).toEqual(DEFAULT);
  });
  it('only items of the wrong shape go back to defaults, the rest is kept', () => {
    const p = loadPick(JSON.stringify({ coin: 'XRP', tf: 7, watch: ['XRP', 'XRP', 'ADA'], heat: 'BTC', hidden: ['tape', 3] }));
    expect(p).toEqual({ coin: 'XRP', tf: '2h', watch: ['XRP', 'ADA'], heat: null, hidden: [] });
  });
  it('a list cleared to nothing is an empty list (it does not go back to the default list)', () => {
    const p = loadPick(JSON.stringify({ watch: [], heat: ['BTC'] }));
    expect(p.watch).toEqual([]);
    expect(marketQuery(p)).toEqual({ watch: '', heat: 'BTC' });
    expect(marketQuery(DEFAULT)).toEqual({});
  });
  it('a picked symbol or timeframe that left the list goes back to the default — the saved list stays', () => {
    const p = { ...DEFAULT, coin: 'DOGE', tf: '3m', watch: ['DOGE', 'XRP'] };
    expect(fit(p, U)).toEqual({ ...p, coin: 'SOL', tf: '2h' });
    expect(fit({ ...DEFAULT, coin: 'DOGE' }, { ...U, coins: ['ADA'] }).coin).toBe('ADA');
    const ok = { ...DEFAULT, coin: 'XRP', tf: '1d' };
    expect(fit(ok, U)).toBe(ok);
    expect(fit(ok, { ...U, coins: [], tfs: [] })).toBe(ok);      // without the list received it touches nothing
  });
  it('exchange names and bar timeframes', () => {
    expect([venueKo('OKX'), venueKo('BINANCE'), venueKo(undefined)]).toEqual(['OKX', 'Binance', '']);
    expect([tfSec('5m'), tfSec('2h'), tfSec('1d'), tfSec('1w'), tfSec('')]).toEqual([300, 7200, 86400, 0, 0]);
    expect([tfKo('15m'), tfKo('2h'), tfKo('1d')]).toEqual(['15m', '2h', '1d']);
  });
});
