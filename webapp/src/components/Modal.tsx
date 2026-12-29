import type { ReactNode } from 'react';

/** In-page window. It is the browser's dialog, so Esc closes it and Tab does not leave for the page behind. Clicking the backdrop also closes it. */
export default function Modal({ title, onClose, children }: { title: string; onClose: () => void; children: ReactNode }) {
  return (
    <dialog className="modal" aria-label={title} ref={d => { if (d && !d.open) d.showModal(); }} onClose={onClose} onClick={e => { if (e.target === e.currentTarget) onClose(); }}>
      <div className="panel"><b>{title}</b>{children}</div>
    </dialog>
  );
}
