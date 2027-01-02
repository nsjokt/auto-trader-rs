import { useEffect, useRef } from 'react';
import type { Engine, Extra } from '../api';
import { pnlClass, usd, usdPct } from '../lib/format';
import { srv, t } from '../i18n';
import { about } from '../lib/strategy';

/** The same as on the Ops page (at-web calc/ops.rs): waiting for data or a strategy that cannot be compared is no fault. */
export const BAD = (b: string) => b !== 'ok' && b !== 'none' && b !== 'wait' && b !== 'unsupported';

export default function EngineList({ engines, selected, onSelect, extras }:
  { engines: Engine[]; selected?: string; onSelect: (e: string) => void; extras?: Extra[] }) {
  const groups: { label: string; items: Engine[] }[] = [];
  for (const e of engines) {
    const g = groups.find(x => x.label === e.group_label);
    if (g) g.items.push(e); else groups.push({ label: e.group_label, items: [e] });
  }
  // list height = height left on screen now (the summary row above varies with content, so a fixed CSS value pushed the last row off screen, 12-24) · keep the selected engine visible in the list
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const el = box.current; if (!el) return;
    const fit = () => { el.style.maxHeight = `${innerHeight - Math.max(el.getBoundingClientRect().top, 8) - 8}px`; };
    fit(); el.querySelector('.erow.sel')?.scrollIntoView({ block: 'nearest' });
    addEventListener('scroll', fit, { passive: true }); addEventListener('resize', fit);
    return () => { removeEventListener('scroll', fit); removeEventListener('resize', fit); };
  }, [engines.length, selected]);
  return (
    <div className="panel elist" ref={box}>
      {groups.map(g => (
        <div key={g.label}>
          <h4>{srv(g.label)}</h4>
          {g.items.map(e => (
            <a key={e.engine} className={'erow' + (e.engine === selected ? ' sel' : '')} title={e.engine}
               onClick={() => onSelect(e.engine)} href="#" onClickCapture={ev => ev.preventDefault()}>
              <span>
                {srv(e.label)}
                {e.status !== 'active' && <span className="badge"> {e.status === 'paused' ? t('paused') : t('off')}</span>}
                {e.error && <span className="badge bad" title={srv(e.error)}> {t('unreadable')}</span>}
                {BAD(e.parity_badge) && <span className="badge bad"> {t('Parity')}</span>}
                <small className="edesc muted">{about(e.group, e.about).short}</small>
              </span>
              <span>
                {e.open > 0 && <span className="muted">{t('Open')} {e.open} · </span>}
                <span className={pnlClass(e.stats.pnl_usd)}>{usdPct(e.stats.pnl_usd, e.stats.pnl_pct)}</span>
              </span>
            </a>
          ))}
        </div>
      ))}
      {extras && extras.length > 0 && <details>
        <summary className="muted" style={{ margin: '10px 0 4px', cursor: 'pointer' }}>{t('Outside the list — included in account P&L')}</summary>
        {extras.map(x => (
          <div key={x.key}>
            <div className="erow"><span>{srv(x.label)} <span className="muted">{t('{n} trades', { n: x.n })}</span></span><span className={pnlClass(x.pnl_usd)}>{usd(x.pnl_usd)}</span></div>
            {x.engines.map(e => <div key={e.engine} className="erow muted" style={{ paddingLeft: 16, fontSize: 12 }}>
              <span>{e.engine} · {t('{n} trades', { n: e.n })}</span><span>{usd(e.pnl_usd)}</span></div>)}
          </div>
        ))}
      </details>}
    </div>
  );
}

/** For narrow screens — a select box instead of the list (on phones the two-column layout squeezed the right side to 60px). */
export function EngineSelect({ engines, selected, onSelect }:
  { engines: Engine[]; selected?: string; onSelect: (e: string) => void }) {
  const groups = [...new Set(engines.map(e => e.group_label))];
  return (
    <select className="emobile" value={selected ?? ''} onChange={ev => onSelect(ev.target.value)}>
      {groups.map(g => (
        <optgroup key={g} label={srv(g)}>
          {engines.filter(e => e.group_label === g).map(e => (
            <option key={e.engine} value={e.engine}>
              {srv(e.label)}{e.open > 0 ? ` · ${t('Open')} ${e.open}` : ''} · {usdPct(e.stats.pnl_usd, e.stats.pnl_pct)}
              {e.status === 'paused' ? ` · ${t('paused')}` : ''}{e.error ? ` · ${t('unreadable')}` : ''}{BAD(e.parity_badge) ? ` · ${t('parity check')}` : ''}
            </option>
          ))}
        </optgroup>
      ))}
    </select>
  );
}
