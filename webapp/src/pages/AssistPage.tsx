// M78 Assist screen (12-18, user "proceed with all pending decisions"): question → Opus answers in OpenUI Lang (tables, charts) → the server checks the numbers against the snapshot.
// With an invented number it draws nothing and says 'cannot verify'. This file is lazy-loaded (main.tsx) — OpenUI stays out of the other screens' bundles.
import { useState } from 'react';
import { Renderer } from '@openuidev/react-lang';
import { ThemeProvider } from '@openuidev/react-ui';
import '@openuidev/react-ui/components.css';
import { bodyOf } from '../api';
import { srv, t } from '../i18n';
import { assistLib } from '../assist/lib';

type Ans = { lang: string; unverified: string[]; ok: boolean; error: string | null; snapshot_date?: string };

export default function AssistPage() {
  const [q, setQ] = useState('');
  const [busy, setBusy] = useState(false);
  const [ans, setAns] = useState<Ans | null>(null);

  async function ask() {
    if (!q.trim() || busy) return;
    setBusy(true); setAns(null);
    try {
      const r = await fetch('/api/assist/ui', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ question: q }) });
      const d = await bodyOf(r);
      if (!r.ok) throw new Error(d.error ?? t('Server answered {status}', { status: r.status }));
      if (typeof d.lang !== 'string' || !Array.isArray(d.unverified)) throw new Error(t('The server answer is missing fields'));
      setAns(d);
    } catch (e) {
      setAns({ lang: '', unverified: [], ok: false, error: (e as Error).message });
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="page" style={{ maxWidth: 900, margin: '0 auto', padding: 12 }}>
      <h2>{t('Assist')}</h2>
      <p className="muted">{t('Answers rest only on the operations snapshot. No buy or sell advice. Answered through the Claude subscription, with no separate charge.')}</p>
      <textarea id="assist-q" value={q} onChange={(e) => setQ(e.target.value)} rows={3} style={{ width: '100%' }}
        placeholder={t('e.g. realised P&L by engine as a table and bars')} onKeyDown={(e) => { if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) ask(); }} />
      <button id="assist-go" onClick={ask} disabled={busy || !q.trim()}>{busy ? t('Writing the answer…') : t('Ask')}</button>
      {ans && (
        <div style={{ marginTop: 12 }}>
          {ans.snapshot_date && <div className="muted">{t('Snapshot')} {ans.snapshot_date}</div>}
          {ans.error && <div className="bad">{t('Failed')}: {srv(ans.error)}</div>}
          {!ans.error && !ans.ok && (
            <div className="bad">{t('Cannot verify — the answer has numbers not in the snapshot, so it was not drawn')}: {ans.unverified.join(', ')}</div>
          )}
          {ans.ok && <div id="assist-answer"><ThemeProvider mode="dark"><Renderer response={ans.lang} library={assistLib} isStreaming={false} /></ThemeProvider></div>}
          {ans.lang && <details><summary className="muted">{t('Source (OpenUI Lang)')}</summary><pre style={{ whiteSpace: 'pre-wrap' }}>{ans.lang}</pre></details>}
        </div>
      )}
    </div>
  );
}
