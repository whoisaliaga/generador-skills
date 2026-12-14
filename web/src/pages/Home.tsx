import { useEffect, useState } from 'react';
import { api } from '../api/client';
import type { Status } from '../api/types';
import { useI18n } from '../i18n/I18nProvider';
import { errorText } from '../lib/errors';
import { routeHash } from '../lib/route';

function CheckItem({ ok, label, detail }: { ok: boolean; label: string; detail?: string }) {
  const { t } = useI18n();
  return (
    <li className={ok ? 'check check--ok' : 'check check--todo'}>
      <span className="check__mark" aria-hidden="true">
        {ok ? '✓' : '○'}
      </span>
      <span className="visually-hidden">{ok ? t('common.confirm') : t('common.unknown')}</span>
      <span className="check__label">{label}</span>
      {detail ? <span className="check__detail">{detail}</span> : null}
    </li>
  );
}

/** Status checklist: provider, required secrets, problems, next step. */
export function HomePage() {
  const { t } = useI18n();
  const [status, setStatus] = useState<Status | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    api
      .status()
      .then((next) => {
        if (alive) setStatus(next);
      })
      .catch((failure: unknown) => {
        if (alive) setError(errorText(failure, t));
      });
    return () => {
      alive = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  if (error) return <p className="alert alert--error">{error}</p>;
  if (!status) return <p className="muted">{t('common.loading')}</p>;

  const provider = status.providers.find((item) => item.name === status.provider.name);
  const providerKey = provider?.needs_key ?? null;
  const providerSecret = providerKey
    ? status.secrets.find((secret) => secret.name === providerKey)
    : undefined;
  const providerOk =
    status.provider.name !== '' &&
    (!status.provider.requires_key || providerSecret?.status === 'set');
  const required = status.secrets.filter((secret) => secret.required);
  const secretsOk = required.every((secret) => secret.status === 'set');
  const ready = providerOk && secretsOk && status.problems === 0;
  const problemList = status.problem_list ?? [];

  return (
    <div className="page">
      <header className="page__head">
        <h1>{t('home.title')}</h1>
        <p className="muted">{t('home.subtitle')}</p>
      </header>

      {problemList.length > 0 ? (
        <section className="alert alert--warn" aria-labelledby="problem-list-title">
          <h2 id="problem-list-title">{t('home.problemList')}</h2>
          <ul className="checklist">
            {problemList.map((problem) => {
              // The server sends the same sentence `skillgen check` prints; the fix command after
              // "fix: " is shown verbatim so the user can copy it.
              const [text, fix] = problem.message.split('fix: ');
              return (
                <li key={problem.code}>
                  <span>{text}</span>
                  {fix ? (
                    <>
                      {' fix: '}
                      <code>{fix}</code>
                    </>
                  ) : null}
                </li>
              );
            })}
          </ul>
        </section>
      ) : null}

      <section className="card" aria-labelledby="checklist-title">
        <h2 id="checklist-title">{t('home.checklist')}</h2>
        <ul className="checklist">
          <CheckItem
            ok={providerOk}
            label={t('home.provider')}
            detail={
              status.provider.name === ''
                ? t('home.providerMissing')
                : t('home.providerValue', {
                    name: provider?.label ?? status.provider.name,
                    source: status.provider.source,
                  })
            }
          />
          {required.map((secret) => (
            <CheckItem
              key={secret.name}
              ok={secret.status === 'set'}
              label={t('home.secret', { name: secret.name })}
              detail={
                secret.status === 'set'
                  ? t('home.secretSet', { length: secret.length ?? 0 })
                  : t('home.secretUnset')
              }
            />
          ))}
          <CheckItem
            ok={status.problems === 0}
            label={t('home.problems')}
            detail={status.problems === 0 ? t('home.problemsNone') : String(status.problems)}
          />
        </ul>
      </section>

      <section className="card">
        <h2>{t('home.next')}</h2>
        <p>{ready ? t('home.ready') : t('home.needSetup')}</p>
        <a className="btn btn--primary" href={routeHash(ready ? 'create' : 'setup')}>
          {ready ? t('home.goCreate') : t('home.goSetup')}
        </a>
      </section>

      <dl className="kv">
        <div>
          <dt>{t('home.dir')}</dt>
          <dd>
            <code>{status.settings.config_dir}</code>
          </dd>
        </div>
        <div>
          <dt>{t('home.outDir')}</dt>
          <dd>
            <code>{status.settings.out_dir.value}</code>
          </dd>
        </div>
        <div>
          <dt>{t('home.version', { version: status.version })}</dt>
          <dd>
            <code>{status.settings.model.value}</code>
          </dd>
        </div>
      </dl>
    </div>
  );
}
