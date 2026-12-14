import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { App } from './App';
import { bootSession } from './api/client';
import { I18nProvider } from './i18n/I18nProvider';
import './styles/app.css';

// Read the token from the fragment and strip it from the address bar before
// anything renders. It lives in memory only.
bootSession();

const container = document.getElementById('root');
if (!container) throw new Error('the page has no #root element');

createRoot(container).render(
  <StrictMode>
    <I18nProvider>
      <App />
    </I18nProvider>
  </StrictMode>,
);
