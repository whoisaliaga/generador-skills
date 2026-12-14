import { useEffect, useState } from 'react';
import { onUnauthorized } from './api/client';
import { useHashRoute } from './hooks/useHashRoute';
import { useI18n } from './i18n/I18nProvider';
import { routeHash } from './lib/route';
import type { Route } from './lib/route';
import { HomePage } from './pages/Home';
import { SetupPage } from './pages/Setup';
import { CreatePage } from './pages/Create';
import { SkillsPage } from './pages/Skills';
import { SkillDetailPage } from './pages/SkillDetail';
import { UpdatePage } from './pages/Update';
import { SuggestPage } from './pages/Suggest';

function CurrentPage({ route }: { route: Route }) {
  switch (route.page) {
    case 'setup':
      return <SetupPage />;
    case 'create':
      return <CreatePage />;
    case 'skills':
      return <SkillsPage />;
    case 'skill':
      return <SkillDetailPage name={route.skill} />;
    case 'update':
      return <UpdatePage name={route.skill} />;
    case 'suggest':
      return <SuggestPage name={route.skill} />;
    case 'home':
    default:
      return <HomePage />;
  }
}

function AuthScreen() {
  const { t } = useI18n();
  return (
    <section className="card auth" role="alert">
      <h1>{t('auth.title')}</h1>
      <p>{t('auth.body')}</p>
      <p className="muted">{t('auth.hint')}</p>
    </section>
  );
}

/** Shell: header, language switch, hash route and the 401 screen. */
export function App() {
  const { t, lang, setLang } = useI18n();
  const route = useHashRoute();
  const [authFailed, setAuthFailed] = useState(false);

  useEffect(() => onUnauthorized(() => setAuthFailed(true)), []);

  const links: { page: 'home' | 'setup' | 'create' | 'skills'; label: string }[] = [
    { page: 'home', label: t('nav.home') },
    { page: 'setup', label: t('nav.setup') },
    { page: 'create', label: t('nav.create') },
    { page: 'skills', label: t('nav.skills') },
  ];

  return (
    <div className="app">
      <a className="skip-link" href="#content">
        {t('app.skipToContent')}
      </a>
      <header className="header">
        <a className="brand" href={routeHash('home')}>
          <span className="brand__mark" aria-hidden="true">
            ⌘
          </span>
          <span>{t('app.title')}</span>
        </a>
        <nav className="nav" aria-label={t('app.title')}>
          <ul className="nav__links">
            {links.map((link) => (
              <li key={link.page}>
                <a
                  href={routeHash(link.page)}
                  aria-current={
                    route.page === link.page || (link.page === 'skills' && route.page === 'skill')
                      ? 'page'
                      : undefined
                  }
                >
                  {link.label}
                </a>
              </li>
            ))}
          </ul>
        </nav>
        <div className="lang">
          <label className="visually-hidden" htmlFor="lang-select">
            {t('nav.language')}
          </label>
          <select
            id="lang-select"
            className="lang__select"
            value={lang}
            onChange={(event) => setLang(event.target.value === 'es' ? 'es' : 'en')}
          >
            <option value="es">{t('nav.spanish')}</option>
            <option value="en">{t('nav.english')}</option>
          </select>
        </div>
      </header>

      <main className="main" id="content">
        <p className="tagline muted">{t('app.tagline')}</p>
        {authFailed ? <AuthScreen /> : <CurrentPage route={route} />}
      </main>

      <footer className="footer">
        <span className="muted">{t('app.title')}</span>
      </footer>
    </div>
  );
}
