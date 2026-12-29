import { t } from '../i18n';

/** One line when part of a cell could not be read — the rest still shows. With no reason (everything was read) it draws nothing. */
export default function Lost({ what, why }: { what: string; why?: string | null }) {
  return why ? <div className="down bad">{t('{what} unreadable — {why}', { what, why })}</div> : null;
}
