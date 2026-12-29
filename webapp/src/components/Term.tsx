import { useRef, useState, type ReactNode } from 'react';
import { msg, t } from '../i18n';

/** Words a first-time user may not know → one or two plain sentences (translated where drawn). */
export const GLOSSARY = {
  paper: msg('Paper trading: it buys and sells with pretend money at real exchange prices. No order reaches an exchange.'),
  safeguards: msg('Safeguards: automatic checks that real orders stay off, leverage and order limits hold, stops are watched and the wallets match the ledger.'),
  realised: msg('Realised P&L: profit or loss from trades that are already closed. Positions still open are not counted.'),
  unrealised: msg('Unrealised P&L: what open positions would make or lose if they were closed at the current price.'),
  drawdown: msg('Largest drop: the biggest fall from a previous high. It shows how bad the worst stretch was.'),
  parity: msg('Backtest comparison: checks that paper trades happened on the same days at the same prices as a replay of the same rules. A difference points to a problem in the program.'),
  covering: msg('Covering: when the main trading program stops, a second program takes over watching stops and exits. It makes no new entries.'),
  perp: msg('Perpetual: a futures contract with no expiry date. It can go short (earn when the price falls); a small fee (funding) is paid or received every few hours.'),
  kimp: msg('Kimp: how much higher (or lower) a coin trades in Korea than abroad, in percent.'),
  winrate: msg('Win rate: the share of closed trades that made money.'),
  pf: msg('Profit factor: total gains divided by total losses. Above 1 means it made more than it lost.'),
  replay: msg('Replay (backtest): running the same strategy code over past prices to see how it would have done.'),
  alloc: msg('Allocated capital: the money set aside for this strategy. Its returns are measured against this amount.'),
  isolation: msg('Since isolation: since 11/21, when every strategy got its own wallet. Earlier records mixed strategies together.'),
  hedge: msg('Hedge: holding two opposite positions so that price moves cancel out and only the difference is earned.'),
} as const;
export type TermKey = keyof typeof GLOSSARY;

/** A word with a ? next to it. The ? is a real button (keyboard reachable); it opens a short explanation in place, and closes on a second press or Esc. */
export default function Term({ k, children }: { k: TermKey; children: ReactNode }) {
  const [open, setOpen] = useState(false), btn = useRef<HTMLButtonElement>(null);
  return (
    <span className="term" onKeyDown={e => { if (e.key === 'Escape' && open) { e.stopPropagation(); setOpen(false); btn.current?.focus(); } }}>
      {children}
      <button type="button" ref={btn} className="q" aria-expanded={open} aria-label={t('What does this mean?')} onClick={e => { e.stopPropagation(); setOpen(o => !o); }}>?</button>
      {open && <span className="tbox" role="note">{t(GLOSSARY[k])}</span>}
    </span>
  );
}
