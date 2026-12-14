import { useEffect, useState } from 'react';
import { api } from '../api/client';
import type { LiveService, SecretInfo, Status } from '../api/types';
import { ConfirmDialog } from '../components/ConfirmDialog';
import { useI18n } from '../i18n/I18nProvider';
import { errorText } from '../lib/errors';

type Notice = { kind: 'ok' | 'error'; text: string } | null;

/** Setup: provider choice, secrets with their reasons, settings and live checks. */
export function SetupPage() {
  const { t } = useI18n();
  const [status, setStatus] = useState<Status | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [inputs, setInputs] = useState<Record<string, string>>({});
  const [notice, setNotice] = useState<Notice>(null);
  const [cardErrors, setCardErrors] = useState<Record<string, string>>({});
  const [busy, setBusy] = useState<Record<string, boolean>>({});
  const [removeTarget, setRemoveTarget] = useState<SecretInfo | null>(null);
  const [liveOpen, setLiveOpen] = useState(false);
  const [liveBusy, setLiveBusy] = useState(false);
  const [services, setServices] = useState<LiveService[] | null>(null);
  const [model, setModel] = useState('');
  const [baseUrl, setBaseUrl] = useState('');
  const [outDir, setOutDir] = useState('');

  useEffect(() => {
    let alive = true;
    api
      .status()
      .then((next) => {
        if (!alive) return;
        setStatus(next);
        setModel(next.settings.model.value);
        setBaseUrl(next.settings.base_url.value);
        setOutDir(next.settings.out_dir.value);
      })
      .catch((failure: unknown) => {
        if (alive) setLoadError(errorText(failure, t));
      });
    return () => {
      alive = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  function applySecretResult(name: string, result: { status: 'set' | 'unset'; length?: number }) {
    setStatus((previous) =>
      previous === null
        ? previous
        : {
            ...previous,
            secrets: previous.secrets.map((secret) =>
              secret.name === name
                ? {
                    ...secret,
                    status: result.status,
                    length: result.status === 'set' ? (result.length ?? null) : null,
                    origin: result.status === 'set' ? 'credentials' : 'none',
                  }
                : secret,
            ),
          },
    );
  }

  async function saveSecret(secret: SecretInfo) {
    const value = inputs[secret.name] ?? '';
    if (value.trim() === '') return;
    setCardErrors((previous) => ({ ...previous, [secret.name]: '' }));
    setBusy((previous) => ({ ...previous, [secret.name]: true }));
    try {
      const result = await api.saveSecret(secret.name, value);
      applySecretResult(secret.name, result);
      setInputs((previous) => ({ ...previous, [secret.name]: '' }));
      setNotice({ kind: 'ok', text: t('setup.secretSaved') });
    } catch (failure) {
      setCardErrors((previous) => ({
        ...previous,
        [secret.name]: errorText(failure, t),
      }));
    } finally {
      setBusy((previous) => ({ ...previous, [secret.name]: false }));
    }
  }

  async function removeSecret(secret: SecretInfo) {
    setRemoveTarget(null);
    try {
      await api.removeSecret(secret.name);
      applySecretResult(secret.name, { status: 'unset' });
      setNotice({ kind: 'ok', text: t('setup.removed', { name: secret.name }) });
    } catch (failure) {
      setNotice({ kind: 'error', text: errorText(failure, t) });
    }
  }

  async function chooseProvider(name: string) {
    setBusy((previous) => ({ ...previous, provider: true }));
    try {
      const result = await api.saveSettings({ provider: name });
      setStatus((previous) => (previous === null ? previous : { ...previous, provider: result.provider }));
      setNotice({ kind: 'ok', text: t('setup.providerSaved') });
    } catch (failure) {
      setNotice({ kind: 'error', text: errorText(failure, t) });
    } finally {
      setBusy((previous) => ({ ...previous, provider: false }));
    }
  }

  async function saveSettings() {
    setBusy((previous) => ({ ...previous, settings: true }));
    try {
      const result = await api.saveSettings({ model, base_url: baseUrl, out_dir: outDir });
      setStatus((previous) => (previous === null ? previous : { ...previous, settings: result }));
      setNotice({ kind: 'ok', text: t('setup.settingsSaved') });
    } catch (failure) {
      setNotice({ kind: 'error', text: errorText(failure, t) });
    } finally {
      setBusy((previous) => ({ ...previous, settings: false }));
    }
  }

  async function runLiveCheck() {
    setLiveOpen(false);
    setLiveBusy(true);
    setServices(null);
    try {
      const result = await api.liveCheck();
      setServices(result.services);
    } catch (failure) {
      setNotice({ kind: 'error', text: errorText(failure, t) });
    } finally {
      setLiveBusy(false);
    }
  }

  if (loadError) return <p className="alert alert--error">{loadError}</p>;
  if (!status) return <p className="muted">{t('common.loading')}</p>;

  return (
    <div className="page">
      <header className="page__head">
        <h1>{t('setup.title')}</h1>
        <p className="muted">{t('setup.subtitle')}</p>
      </header>

      {notice ? (
        <p className={`alert alert--${notice.kind === 'ok' ? 'ok' : 'error'}`} role="status">
          {notice.text}
        </p>
      ) : null}

      <section className="card" aria-labelledby="provider-title">
        <h2 id="provider-title">{t('setup.providerTitle')}</h2>
        <div className="field">
          <label htmlFor="provider-select">{t('setup.providerLabel')}</label>
          <select
            id="provider-select"
            value={status.provider.name}
            disabled={busy.provider === true}
            onChange={(event) => void chooseProvider(event.target.value)}
          >
            {status.providers.map((provider) => (
              <option key={provider.name} value={provider.name}>
                {provider.label}
              </option>
            ))}
          </select>
          <p className="muted">{t('setup.providerSource', { source: status.provider.source })}</p>
        </div>
        <ul className="providers">
          {status.providers.map((provider) => (
            <li key={provider.name} className="provider">
              <h3>{provider.label}</h3>
              <p>{provider.explain}</p>
              {provider.needs_key ? (
                <p className="muted">
                  {provider.needs_key} ({t('common.required')})
                </p>
              ) : null}
            </li>
          ))}
        </ul>
        {status.provider.notice ? (
          <div className="callout callout--warn" role="note">
            <h3>{t('setup.providerNotice')}</h3>
            <p>{status.provider.notice}</p>
          </div>
        ) : null}
      </section>

      <section className="card" aria-labelledby="secrets-title">
        <h2 id="secrets-title">{t('setup.secretsTitle')}</h2>
        <p className="muted">{t('setup.secretsHelp')}</p>
        <ul className="secrets">
          {status.secrets.map((secret) => (
            <li key={secret.name}>
              <div className="secret" role="group" aria-label={secret.name}>
                <div className="secret__head">
                  <h3>
                    {secret.label} <code>{secret.name}</code>
                  </h3>
                  <span className="chip">{secret.required ? t('common.required') : t('common.optional')}</span>
                  <span className={secret.status === 'set' ? 'chip chip--ok' : 'chip'}>
                    {secret.status === 'set' ? t('setup.statusSet') : t('setup.statusUnset')}
                  </span>
                  {secret.status === 'set' && secret.length !== null ? (
                    <span className="muted">{t('common.chars', { count: secret.length })}</span>
                  ) : null}
                  {secret.status === 'set' ? (
                    <span className="muted">{t('setup.origin', { origin: secret.origin })}</span>
                  ) : null}
                </div>

                <p className="secret__line">
                  <span className="label">{t('setup.purpose')}</span>
                  <span>{secret.purpose}</span>
                </p>
                <p className="secret__line">
                  <span className="label">{t('setup.getIt')}</span>
                  <span>{secret.get_it}</span>
                </p>

                {secret.problems.length > 0 ? (
                  <div className="alert alert--warn">
                    <p>{t('setup.secretProblems')}</p>
                    <ul>
                      {secret.problems.map((problem) => (
                        <li key={problem}>{problem}</li>
                      ))}
                    </ul>
                  </div>
                ) : null}

                <div className="field">
                  <label htmlFor={`secret-${secret.name}`}>{t('setup.valueLabel', { name: secret.name })}</label>
                  <div className="row">
                    <input
                      id={`secret-${secret.name}`}
                      type="password"
                      autoComplete="off"
                      spellCheck={false}
                      value={inputs[secret.name] ?? ''}
                      onChange={(event) =>
                        setInputs((previous) => ({ ...previous, [secret.name]: event.target.value }))
                      }
                    />
                    <button
                      type="button"
                      className="btn btn--primary"
                      disabled={(inputs[secret.name] ?? '') === '' || busy[secret.name] === true}
                      onClick={() => void saveSecret(secret)}
                    >
                      {t('setup.saveSecret', { name: secret.name })}
                    </button>
                    {secret.status === 'set' ? (
                      <button
                        type="button"
                        className="btn btn--danger"
                        onClick={() => setRemoveTarget(secret)}
                      >
                        {t('setup.removeSecret', { name: secret.name })}
                      </button>
                    ) : null}
                  </div>
                  {cardErrors[secret.name] ? (
                    <p className="alert alert--error">{cardErrors[secret.name]}</p>
                  ) : null}
                </div>
              </div>
            </li>
          ))}
        </ul>
      </section>

      <section className="card" aria-labelledby="settings-title">
        <h2 id="settings-title">{t('setup.settingsTitle')}</h2>
        <div className="field">
          <label htmlFor="settings-model">{t('setup.model')}</label>
          <input id="settings-model" value={model} onChange={(event) => setModel(event.target.value)} />
        </div>
        <div className="field">
          <label htmlFor="settings-base-url">{t('setup.baseUrl')}</label>
          <input id="settings-base-url" value={baseUrl} onChange={(event) => setBaseUrl(event.target.value)} />
        </div>
        <div className="field">
          <label htmlFor="settings-out-dir">{t('setup.outDir')}</label>
          <input id="settings-out-dir" value={outDir} onChange={(event) => setOutDir(event.target.value)} />
        </div>
        <button
          type="button"
          className="btn btn--primary"
          disabled={busy.settings === true}
          onClick={() => void saveSettings()}
        >
          {t('setup.saveSettings')}
        </button>
      </section>

      <section className="card" aria-labelledby="live-title">
        <h2 id="live-title">{t('setup.liveTitle')}</h2>
        <p className="muted">{t('setup.liveSafe')}</p>
        <button
          type="button"
          className="btn"
          disabled={liveBusy}
          onClick={() => setLiveOpen(true)}
        >
          {liveBusy ? t('setup.liveRunning') : t('setup.liveButton')}
        </button>
        {services ? (
          <ul className="services">
            {services.map((service) => (
              <li key={service.service} className="service">
                <span className={service.ok ? 'chip chip--ok' : 'chip chip--error'}>
                  {service.ok ? t('setup.liveOk') : t('setup.liveFail')}
                </span>
                <strong>{service.service}</strong>
                <span className="muted">{service.detail}</span>
              </li>
            ))}
          </ul>
        ) : null}
      </section>

      <ConfirmDialog
        open={removeTarget !== null}
        title={t('setup.removeConfirmTitle', { name: removeTarget?.name ?? '' })}
        confirmLabel={t('common.remove')}
        danger
        onConfirm={() => {
          if (removeTarget) void removeSecret(removeTarget);
        }}
        onCancel={() => setRemoveTarget(null)}
      >
        <p>{t('setup.removeConfirmBody')}</p>
      </ConfirmDialog>

      <ConfirmDialog
        open={liveOpen}
        title={t('setup.liveConfirmTitle')}
        confirmLabel={t('setup.liveConfirmOk')}
        onConfirm={() => void runLiveCheck()}
        onCancel={() => setLiveOpen(false)}
      >
        <p>{t('setup.liveConfirmBody')}</p>
      </ConfirmDialog>
    </div>
  );
}
