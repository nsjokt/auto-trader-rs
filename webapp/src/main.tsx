import React from 'react';
import ReactDOM from 'react-dom/client';
import { QueryClient, QueryClientProvider, useQuery } from '@tanstack/react-query';
import { BrowserRouter, Navigate, NavLink, Route, Routes } from 'react-router-dom';
import BoardPage from './pages/BoardPage';
import EnginePage from './pages/EnginePage';
import OpsPage from './pages/OpsPage';
import ChartPage from './pages/ChartPage';
import PinePage from './pages/PinePage';
import SettlementPage from './pages/SettlementPage';
import { getNames } from './api';
import { LOCALES, setLang, setNames, t, useLang } from './i18n';

const AssistPage = React.lazy(() => import('./pages/AssistPage'));   // the OpenUI bundle is fetched only for this screen
import './theme.css';

const qc = new QueryClient({ defaultOptions: { queries: { refetchInterval: 10_000, retry: 1 } } });

const on = ({ isActive }: { isActive: boolean }) => (isActive ? 'on' : '');

/** The menu and the screens. Keyed on the language at the root, so every t() below is redrawn when it changes. */
function App() {
  const lang = useLang();
  // strategy names in the other languages, asked for until they are here; until then the screens show the English ones
  useQuery({ queryKey: ['names'], queryFn: async () => { const n = await getNames(); setNames(n); return n; }, enabled: lang !== 'en', staleTime: Infinity, refetchInterval: (q) => (q.state.data ? false : 10_000) });
  return (
    <BrowserRouter basename="/app" key={lang}>
      <nav className="nav">
        <NavLink to="/" end className={on}>{t('Home')}</NavLink>
        <NavLink to="/engines" className={on}>{t('Strategies')}</NavLink>
        <NavLink to="/chart" className={on}>{t('Chart')}</NavLink>
        <NavLink to="/ops" className={on}>{t('Checks')}</NavLink>
        <NavLink to="/pine" className={on}>{t('Tests')}</NavLink>
        <NavLink to="/assist" className={on}>{t('Assist')}</NavLink>
        <NavLink to="/settlement" className={on}>{t('Settlement')}</NavLink>
        <select className="lang" aria-label={t('Language')} value={lang} onChange={(e) => setLang(e.target.value)}>
          {Object.entries(LOCALES).map(([code, l]) => <option key={code} value={code}>{l.name}</option>)}
        </select>
      </nav>
      <Routes>
        <Route path="/" element={<BoardPage />} />
        <Route path="/engines" element={<EnginePage />} />
        <Route path="/engines/:engine" element={<EnginePage />} />
        <Route path="/ops" element={<OpsPage />} />
        <Route path="/chart" element={<ChartPage />} />
        <Route path="/pine" element={<PinePage />} />
        <Route path="/pine/:script/:tag" element={<PinePage />} />
        <Route path="/settlement" element={<SettlementPage />} />
        <Route path="/assist" element={<React.Suspense fallback={<div className="muted">{t('Loading…')}</div>}><AssistPage /></React.Suspense>} />
        <Route path="*" element={<Navigate to="/" replace />} />
      </Routes>
    </BrowserRouter>
  );
}

ReactDOM.createRoot(document.getElementById('root')!).render(
  <React.StrictMode>
    <QueryClientProvider client={qc}>
      <App />
    </QueryClientProvider>
  </React.StrictMode>,
);
