import { useRef, useState } from 'react';
import { ApiError, api, runJob } from '../api/client';
import type { ApplyUpdateResult, ProgressMessage, UpdateAnalysis } from '../api/types';
import { DiffView } from '../components/DiffView';
import { JobProgress } from '../components/JobProgress';
import { useI18n } from '../i18n/I18nProvider';
import { ExternalLink } from '../lib/ExternalLink';
import { errorText } from '../lib/errors';
import { routeHash } from '../lib/route';

/** Update review: analyze as a job, check only what should change, apply. */
export function UpdatePage({ name }: { name: string }) {
  const { t } = useI18n();
  const [analysis, setAnalysis] = useState<UpdateAnalysis | null>(null);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [progress, setProgress] = useState<ProgressMessage[]>([]);
  const [running, setRunning] = useState(false);
  const [applying, setApplying] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [conflict, setConflict] = useState(false);
  const [applied, setApplied] = useState<ApplyUpdateResult | null>(null);
  const controllerRef = useRef<AbortController | null>(null);

  async function analyze() {
    setError(null);
    setConflict(false);
    setApplied(null);
    setAnalysis(null);
    setSelected(new Set());
    setProgress([]);
    setRunning(true);
    const controller = new AbortController();
    controllerRef.current = controller;
    try {
      const result = await runJob<UpdateAnalysis>(
        () => api.startAnalyze(name),
        (messages) => setProgress((previous) => [...previous, ...messages]),
        { signal: controller.signal },
      );
      setAnalysis(result);
      setSelected(new Set(result.items.filter((item) => item.changed).map((item) => item.id)));
    } catch (failure) {
      if (failure instanceof ApiError && failure.code === 'cancelled') {
        setError(t('job.cancelled'));
      } else {
        setError(errorText(failure, t));
      }
    } finally {
      setRunning(false);
      controllerRef.current = null;
    }
  }

  async function apply() {
    if (!analysis || applied) return;
    const accepted = analysis.items
      .filter((item) => item.changed && selected.has(item.id))
      .map((item) => item.id);
    if (accepted.length === 0) return;
    setApplying(true);
    setError(null);
    try {
      const result = await api.applyUpdate({ analysis_id: analysis.analysis_id, accepted });
      setApplied(result);
      setConflict(false);
    } catch (failure) {
      if (failure instanceof ApiError && failure.code === 'conflict') {
        setConflict(true);
      } else {
        setError(errorText(failure, t));
      }
    } finally {
      setApplying(false);
    }
  }

  const changed = analysis?.items.filter((item) => item.changed) ?? [];
  const allSelected = changed.length > 0 && changed.every((item) => selected.has(item.id));
  const acceptedCount = changed.filter((item) => selected.has(item.id)).length;

  function toggle(id: string) {
    setSelected((previous) => {
      const next = new Set(previous);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  }

  function toggleAll() {
    setSelected(allSelected ? new Set() : new Set(changed.map((item) => item.id)));
  }

  return (
    <div className="page">
      <header className="page__head">
        <h1>{t('update.title', { name })}</h1>
        <p className="muted">{t('update.subtitle')}</p>
      </header>

      <div className="actions">
        <button type="button" className="btn btn--primary" disabled={running} onClick={() => void analyze()}>
          {t('update.analyze')}
        </button>
        <a className="btn" href={routeHash('skills')}>
          {t('skills.detail.back')}
        </a>
      </div>

      {running ? (
        <JobProgress messages={progress} running onCancel={() => controllerRef.current?.abort()} />
      ) : null}

      {error ? (
        <p className="alert alert--error" role="alert">
          {error}
        </p>
      ) : null}

      {conflict ? (
        <section className="callout callout--warn" role="alert">
          <h2>{t('update.conflictTitle')}</h2>
          <p>{t('update.conflictBody')}</p>
          <button type="button" className="btn btn--primary" onClick={() => void analyze()}>
            {t('update.reanalyze')}
          </button>
        </section>
      ) : null}

      {applied ? (
        <div className="success" role="status">
          <p>{t('update.applied', { count: applied.applied })}</p>
          <p>{t('update.path', { path: applied.path })}</p>
          <p className="label">{t('create.reloadHint')}</p>
          <p className="reload-hint">{applied.reload_hint}</p>
        </div>
      ) : null}

      {analysis && !conflict ? (
        <>
          <section className="card" aria-labelledby="items-title">
            <h2 id="items-title">{t('update.items')}</h2>
            {analysis.items.length === 0 ? (
              <p className="muted">{t('update.noItems')}</p>
            ) : (
              <>
                <table className="table">
                  <thead>
                    <tr>
                      <th scope="col">
                        <input
                          type="checkbox"
                          aria-label={t('update.selectAll')}
                          checked={allSelected}
                          disabled={changed.length === 0}
                          onChange={toggleAll}
                        />
                      </th>
                      <th scope="col">{t('update.colSubject')}</th>
                      <th scope="col">{t('update.colStated')}</th>
                      <th scope="col">{t('update.colLatest')}</th>
                      <th scope="col">{t('update.colVerdict')}</th>
                      <th scope="col">{t('skills.source')}</th>
                      <th scope="col">{t('update.colReason')}</th>
                    </tr>
                  </thead>
                  <tbody>
                    {analysis.items.map((item) => (
                      <tr key={item.id} className={item.changed ? 'row--changed' : undefined}>
                        <td>
                          {item.changed ? (
                            <input
                              type="checkbox"
                              aria-label={`${t('update.colChanged')}: ${item.subject}`}
                              checked={selected.has(item.id)}
                              onChange={() => toggle(item.id)}
                            />
                          ) : (
                            <span className="muted" aria-hidden="true">
                              —
                            </span>
                          )}
                        </td>
                        <td>{item.subject}</td>
                        <td>
                          <code>{item.stated}</code>
                        </td>
                        <td>{item.latest ?? '—'}</td>
                        <td>
                          <span className={`chip chip--${item.verdict}`}>
                            {t(`update.verdict.${item.verdict}`)}
                          </span>
                        </td>
                        <td>
                          {item.source_url ? (
                            <ExternalLink href={item.source_url}>{item.source_url}</ExternalLink>
                          ) : (
                            <span className="muted">—</span>
                          )}
                        </td>
                        <td>{item.reason ?? ''}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
                <div className="actions">
                  {applied ? (
                    <>
                      <button
                        type="button"
                        className="btn btn--primary btn--done"
                        disabled
                        aria-disabled="true"
                      >
                        {t('update.appliedDone')}
                      </button>
                      <button
                        type="button"
                        className="btn"
                        disabled={running}
                        onClick={() => void analyze()}
                      >
                        {t('update.reanalyze')}
                      </button>
                    </>
                  ) : (
                    <>
                      <button
                        type="button"
                        className="btn btn--primary"
                        disabled={acceptedCount === 0 || applying}
                        onClick={() => void apply()}
                      >
                        {t('update.apply')}
                      </button>
                      {acceptedCount === 0 ? (
                        <p className="muted">{t('update.nothingSelected')}</p>
                      ) : null}
                    </>
                  )}
                </div>
              </>
            )}
          </section>

          <section className="card" aria-labelledby="diff-title">
            <h2 id="diff-title">{t('update.diffTitle')}</h2>
            <DiffView lines={analysis.diff} />
          </section>
        </>
      ) : null}
    </div>
  );
}
