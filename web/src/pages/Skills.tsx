import { useCallback, useEffect, useState } from 'react';
import { api, runJob } from '../api/client';
import type { ProgressMessage, SkillSummary, StaleOverview } from '../api/types';
import { JobProgress } from '../components/JobProgress';
import { StaleBadge } from '../components/StaleBadge';
import { useI18n } from '../i18n/I18nProvider';
import { errorText } from '../lib/errors';
import { routeHash } from '../lib/route';

/** Installed skills with lint chips and stale badges, plus the refresh job. */
export function SkillsPage() {
  const { t } = useI18n();
  const [skills, setSkills] = useState<SkillSummary[] | null>(null);
  const [overview, setOverview] = useState<StaleOverview | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [progress, setProgress] = useState<ProgressMessage[]>([]);
  const [running, setRunning] = useState(false);

  const load = useCallback(async () => {
    setError(null);
    try {
      const [list, stale] = await Promise.all([api.skills(), api.stale()]);
      setSkills(list);
      setOverview(stale);
    } catch (failure) {
      setError(errorText(failure, t));
    }
  }, [t]);

  useEffect(() => {
    void load();
  }, [load]);

  async function refresh() {
    setRunning(true);
    setProgress([]);
    setError(null);
    try {
      await runJob(
        () => api.refreshStale(true),
        (messages) => setProgress((previous) => [...previous, ...messages]),
      );
      await load();
    } catch (failure) {
      setError(errorText(failure, t));
    } finally {
      setRunning(false);
    }
  }

  if (error) return <p className="alert alert--error">{error}</p>;
  if (!skills) return <p className="muted">{t('common.loading')}</p>;

  // The server summary can read as stale when nothing has ever been checked;
  // show a neutral prompt whenever every skill is still unknown.
  const nothingChecked =
    overview !== null &&
    overview.statuses.length > 0 &&
    overview.statuses.every((status) => status.state === 'unknown');

  return (
    <div className="page">
      <header className="page__head">
        <h1>{t('skills.title')}</h1>
        <p className="muted">{t('skills.subtitle')}</p>
      </header>

      {overview ? (
        <section className="card" aria-labelledby="stale-summary">
          <h2 id="stale-summary">{t('skills.summary')}</h2>
          <p>{nothingChecked ? t('skills.summaryUnknown') : overview.summary.text}</p>
          <button type="button" className="btn" disabled={running} onClick={() => void refresh()}>
            {running ? t('skills.refreshing') : t('skills.refresh')}
          </button>
          {running ? <JobProgress messages={progress} running /> : null}
        </section>
      ) : null}

      {skills.length === 0 ? (
        <section className="card">
          <p>{t('skills.empty')}</p>
          <a className="btn btn--primary" href={routeHash('create')}>
            {t('skills.create')}
          </a>
        </section>
      ) : (
        <ul className="skill-list">
          {skills.map((skill) => (
            <li key={skill.name} className="card skill">
              <div className="skill__head">
                <h2>
                  <a href={routeHash('skill', skill.name)} aria-label={t('skills.open', { name: skill.name })}>
                    {skill.name}
                  </a>
                </h2>
                <div className="chips">
                  <span className={skill.lint.errors > 0 ? 'chip chip--error' : 'chip'}>
                    {t('common.errors', { count: skill.lint.errors })}
                  </span>
                  <span className={skill.lint.warnings > 0 ? 'chip chip--warn' : 'chip'}>
                    {t('common.warnings', { count: skill.lint.warnings })}
                  </span>
                  <span className="chip">{t('common.tokens', { count: skill.lint.tokens })}</span>
                </div>
              </div>
              <p>{skill.description}</p>
              <StaleBadge stale={skill.stale} />
              <div className="actions">
                <a className="btn" href={routeHash('update', skill.name)} aria-label={t('skills.update', { name: skill.name })}>
                  {t('update.title', { name: skill.name })}
                </a>
                <a
                  className="btn"
                  href={routeHash('suggest', skill.name)}
                  aria-label={t('skills.suggest', { name: skill.name })}
                >
                  {t('skills.detail.suggest')}
                </a>
              </div>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
