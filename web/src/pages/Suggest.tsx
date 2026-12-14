import { useState } from 'react';
import { ApiError, api, runJob } from '../api/client';
import type { ProgressMessage, SuggestResult } from '../api/types';
import { JobProgress } from '../components/JobProgress';
import { useI18n } from '../i18n/I18nProvider';
import { ExternalLink } from '../lib/ExternalLink';
import { errorText } from '../lib/errors';
import { routeHash } from '../lib/route';

/** Report-only market topics: needs Tavily, never writes a file. */
export function SuggestPage({ name }: { name: string }) {
  const { t } = useI18n();
  const [result, setResult] = useState<SuggestResult | null>(null);
  const [progress, setProgress] = useState<ProgressMessage[]>([]);
  const [running, setRunning] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notConfigured, setNotConfigured] = useState(false);

  async function suggest() {
    setRunning(true);
    setProgress([]);
    setError(null);
    setNotConfigured(false);
    try {
      const next = await runJob<SuggestResult>(
        () => api.startSuggest(name),
        (messages) => setProgress((previous) => [...previous, ...messages]),
      );
      setResult(next);
    } catch (failure) {
      if (failure instanceof ApiError && failure.code === 'not_configured') {
        setNotConfigured(true);
      } else {
        setError(errorText(failure, t));
      }
    } finally {
      setRunning(false);
    }
  }

  return (
    <div className="page">
      <header className="page__head">
        <h1>{t('suggest.title', { name })}</h1>
        <p className="muted">{t('suggest.subtitle')}</p>
      </header>

      <div className="actions">
        <button type="button" className="btn btn--primary" disabled={running} onClick={() => void suggest()}>
          {t('suggest.run')}
        </button>
        <a className="btn" href={routeHash('skill', name)}>
          {t('common.back')}
        </a>
      </div>

      {running ? <JobProgress messages={progress} running /> : null}

      {notConfigured ? (
        <div className="callout callout--warn" role="alert">
          <p>{t('suggest.notConfigured')}</p>
          <a className="btn" href={routeHash('setup')}>
            {t('suggest.goSetup')}
          </a>
        </div>
      ) : null}

      {error ? (
        <p className="alert alert--error" role="alert">
          {error}
        </p>
      ) : null}

      {result ? (
        <section className="card" aria-labelledby="suggestions-title">
          <h2 id="suggestions-title">{t('suggest.title', { name })}</h2>
          <p className="muted">{t('suggest.reportOnly')}</p>
          {result.suggestions.length === 0 ? (
            <p className="muted">{t('suggest.empty')}</p>
          ) : (
            <ul className="suggestions">
              {result.suggestions.map((suggestion) => (
                <li key={suggestion.title} className="suggestion">
                  <h3>{suggestion.title}</h3>
                  <p>
                    <span className="label">{t('suggest.why')}</span>
                    <span>{suggestion.why}</span>
                  </p>
                  <p>
                    <span className="label">{t('suggest.source')}</span>
                    <ExternalLink href={suggestion.evidence_url}>{suggestion.evidence_url}</ExternalLink>
                  </p>
                </li>
              ))}
            </ul>
          )}
        </section>
      ) : null}
    </div>
  );
}
