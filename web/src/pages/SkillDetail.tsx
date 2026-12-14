import { useEffect, useState } from 'react';
import { api } from '../api/client';
import type { SkillDetail } from '../api/types';
import { LintPanel } from '../components/LintPanel';
import { useI18n } from '../i18n/I18nProvider';
import { errorText } from '../lib/errors';
import { routeHash } from '../lib/route';

/** One installed skill: raw SKILL.md as text, its lint findings, and next actions. */
export function SkillDetailPage({ name }: { name: string }) {
  const { t } = useI18n();
  const [skill, setSkill] = useState<SkillDetail | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    setSkill(null);
    setError(null);
    api
      .skill(name)
      .then((next) => {
        if (alive) setSkill(next);
      })
      .catch((failure: unknown) => {
        if (alive) setError(errorText(failure, t));
      });
    return () => {
      alive = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [name]);

  if (error) return <p className="alert alert--error">{error}</p>;
  if (!skill) return <p className="muted">{t('common.loading')}</p>;

  return (
    <div className="page">
      <header className="page__head">
        <h1>{t('skills.detail.title', { name: skill.name })}</h1>
        <p className="muted">
          <span className="label">{t('skills.detail.path')}</span> <code>{skill.path}</code>
        </p>
      </header>

      <div className="actions">
        <a className="btn" href={routeHash('update', skill.name)}>
          {t('update.title', { name: skill.name })}
        </a>
        <a className="btn" href={routeHash('suggest', skill.name)}>
          {t('skills.detail.suggest')}
        </a>
        <a className="btn" href={routeHash('skills')}>
          {t('skills.detail.back')}
        </a>
      </div>

      <section className="card" aria-labelledby="raw-title">
        <h2 id="raw-title">{t('skills.detail.raw')}</h2>
        <pre className="pre">{skill.raw}</pre>
      </section>

      <section className="card" aria-labelledby="lint-title">
        <h2 id="lint-title">{t('skills.detail.lint')}</h2>
        <LintPanel lint={skill.lint} />
      </section>
    </div>
  );
}
