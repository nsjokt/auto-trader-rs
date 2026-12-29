import { PERIODS, type Period } from '../api';
import { t } from '../i18n';

export default function PeriodPicker({ value, onChange }: { value: Period; onChange: (p: Period) => void }) {
  return (
    <span style={{ display: 'flex', gap: 4 }}>
      {PERIODS.map(p => (
        <button key={p.v} className={p.v === value ? 'on' : ''} onClick={() => onChange(p.v)}>{t(p.label)}</button>
      ))}
    </span>
  );
}
