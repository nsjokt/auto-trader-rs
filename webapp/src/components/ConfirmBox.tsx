import { useState } from 'react';
import { store } from '../lib/storage';
import { useQueryClient } from '@tanstack/react-query';
import { controlEngine, TOKEN_KEY } from '../api';
import Modal from './Modal';
import { t } from '../i18n';

/** An in-page confirm box instead of the browser dialog (confirm) — the dialog stalls automation tools. */
export default function ConfirmBox({ engine, act, onClose }: { engine: string; act: 'pause' | 'resume'; onClose: () => void }) {
  const qc = useQueryClient();
  const [token, setToken] = useState(() => store.getItem(TOKEN_KEY) ?? '');
  const [msg, setMsg] = useState(''), [busy, setBusy] = useState(false);
  const run = async () => {
    setBusy(true);
    try {
      const r = await controlEngine(engine, act, token);
      if (r.status === 401) { setMsg(t('The control token does not match')); return; }
      if (r.status !== 200 || !r.body.ok) { setMsg(t('Failed: {why}', { why: r.body.error ?? r.status })); return; }
      if (token) store.setItem(TOKEN_KEY, token);
      qc.invalidateQueries();
      onClose();
    } catch { setMsg(t('Connection failed — check on screen whether it changed')); } finally { setBusy(false); }      // with no message the user thinks it froze (batch 12 review P-4)
  };
  return (
    <Modal title={act === 'pause' ? t('Pause the {engine} engine?', { engine }) : t('Resume the {engine} engine?', { engine })} onClose={onClose}>
        <span className="muted">{t('The bot applies it within about 10 seconds. Open positions stay as they are.')}</span>
        <input type="password" placeholder={t('Control token')} value={token} onChange={e => setToken(e.target.value)} />
        {msg && <span className="down">{msg}</span>}
        <span style={{ display: 'flex', gap: 8, justifyContent: 'flex-end' }}>
          <button onClick={onClose}>{t('Cancel')}</button>
          <button className="on" disabled={busy} onClick={run}>{act === 'pause' ? t('Pause') : t('Resume')}</button>
        </span>
    </Modal>
  );
}
