import { useRef, useState } from 'react';
import { ApiError, api, runJob } from '../api/client';
import type {
  InterviewResult,
  JobStart,
  Lint,
  LintFinding,
  ProgressMessage,
  Proposal,
  CreateResult,
  SaveSkillResult,
} from '../api/types';
import { ConfirmDialog } from '../components/ConfirmDialog';
import { JobProgress } from '../components/JobProgress';
import { LintPanel } from '../components/LintPanel';
import { useI18n } from '../i18n/I18nProvider';
import { errorText } from '../lib/errors';
import { isKebabName } from '../lib/names';
import type { TranslationKey } from '../i18n';

const STEPS = [
  'create.step.idea',
  'create.step.interview',
  'create.step.proposal',
  'create.step.generate',
  'create.step.save',
] as const satisfies readonly TranslationKey[];

function findingsOf(details: unknown): LintFinding[] {
  if (details && typeof details === 'object' && Array.isArray((details as Lint).findings)) {
    return (details as Lint).findings ?? [];
  }
  return [];
}

/** Guided creation: idea, interview, editable proposal, generated preview, save. */
export function CreatePage() {
  const { t } = useI18n();
  const [step, setStep] = useState(0);
  const [idea, setIdea] = useState('');
  const [interview, setInterview] = useState<InterviewResult | null>(null);
  const [answers, setAnswers] = useState<Record<string, string>>({});
  const [skipped, setSkipped] = useState<Record<string, boolean>>({});
  const [proposal, setProposal] = useState<Proposal | null>(null);
  const [preview, setPreview] = useState<CreateResult | null>(null);
  const [saved, setSaved] = useState<SaveSkillResult | null>(null);
  const [progress, setProgress] = useState<ProgressMessage[]>([]);
  const [running, setRunning] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [dialog, setDialog] = useState<'overwrite' | 'lint' | null>(null);
  const [conflictFindings, setConflictFindings] = useState<LintFinding[]>([]);
  const [triggerDraft, setTriggerDraft] = useState('');
  const controllerRef = useRef<AbortController | null>(null);
  // A ref, not state: two clicks in the same tick must see the first save.
  const savingRef = useRef(false);

  async function run<T>(start: () => Promise<JobStart>, apply: (result: T) => void) {
    setError(null);
    setNotice(null);
    setProgress([]);
    setRunning(true);
    const controller = new AbortController();
    controllerRef.current = controller;
    try {
      const result = await runJob<T>(
        start,
        (messages) => setProgress((previous) => [...previous, ...messages]),
        { signal: controller.signal },
      );
      // A step may chain another job; only release the controller we still own.
      if (controllerRef.current === controller) controllerRef.current = null;
      setRunning(false);
      apply(result);
    } catch (failure) {
      if (controllerRef.current === controller) controllerRef.current = null;
      setRunning(false);
      if (failure instanceof ApiError && failure.code === 'cancelled') {
        setNotice(t('job.cancelled'));
      } else {
        setError(errorText(failure, t));
      }
    }
  }

  function cancel() {
    controllerRef.current?.abort();
  }

  function startInterview() {
    if (idea.trim() === '') {
      setError(t('create.ideaRequired'));
      return;
    }
    setSaved(null);
    void run<InterviewResult>(
      () => api.startInterview(idea),
      (result) => {
        setInterview(result);
        if (result.questions.length === 0) {
          setStep(2);
          void startProposal(result);
        } else {
          setStep(1);
        }
      },
    );
  }

  async function startProposal(source: InterviewResult) {
    await run<Proposal>(
      () =>
        api.startProposal({
          idea,
          summary: source.summary,
          questions: source.questions,
          answers: source.questions.map((question) => ({
            id: question.id,
            text: answers[question.id] ?? '',
          })),
        }),
      (result) => {
        setProposal(result);
        setStep(2);
      },
    );
  }

  function generate() {
    if (!proposal || !isKebabName(proposal.name) || proposal.purpose.trim() === '') return;
    setStep(3);
    void run<CreateResult>(
      () =>
        api.startCreate({
          name: proposal.name,
          purpose: proposal.purpose,
          stack: proposal.stack,
          level: proposal.level,
          language: proposal.language,
        }),
      (result) => {
        setPreview(result);
        setSaved(null);
        setStep(4);
      },
    );
  }

  async function save(overwrite: boolean, confirmErrors: boolean) {
    if (!proposal || !preview || savingRef.current) return;
    savingRef.current = true;
    setSaving(true);
    setError(null);
    try {
      const result = await api.saveSkill({
        name: proposal.name,
        raw: preview.raw,
        overwrite,
        confirm_errors: confirmErrors,
      });
      setSaved(result);
      setDialog(null);
    } catch (failure) {
      if (failure instanceof ApiError && failure.code === 'conflict') {
        setDialog('overwrite');
      } else if (failure instanceof ApiError && failure.code === 'lint_errors') {
        setConflictFindings(findingsOf(failure.details));
        setDialog('lint');
      } else {
        setDialog(null);
        setError(errorText(failure, t));
      }
    } finally {
      savingRef.current = false;
      setSaving(false);
    }
  }

  function updateProposal(patch: Partial<Proposal>) {
    setProposal((previous) => (previous === null ? previous : { ...previous, ...patch }));
  }

  function addTrigger() {
    const value = triggerDraft.trim();
    if (!proposal || value === '') return;
    if (!proposal.triggers.includes(value)) {
      updateProposal({ triggers: [...proposal.triggers, value] });
    }
    setTriggerDraft('');
  }

  const nameInvalid = proposal !== null && !isKebabName(proposal.name);
  const stepName = t(STEPS[step] ?? 'create.step.idea');

  return (
    <div className="page">
      <header className="page__head">
        <h1>{t('create.title')}</h1>
        <p className="muted">{t('create.subtitle')}</p>
      </header>

      <nav
        className="steps"
        aria-label={t('create.progressLabel', { current: step + 1, total: STEPS.length, name: stepName })}
      >
        <ol>
          {STEPS.map((key, index) => (
            <li
              key={key}
              className={
                index < step ? 'step step--done' : index === step ? 'step step--current' : 'step step--todo'
              }
              aria-current={index === step ? 'step' : undefined}
            >
              <span className="step__index">{index + 1}</span>
              <span className="step__name">{t(key)}</span>
            </li>
          ))}
        </ol>
      </nav>

      {error ? (
        <p className="alert alert--error" role="alert">
          {error}
        </p>
      ) : null}
      {notice ? (
        <p className="alert alert--ok" role="status">
          {notice}
        </p>
      ) : null}

      {running ? <JobProgress messages={progress} running onCancel={cancel} /> : null}

      {step === 0 ? (
        <section className="card">
          <div className="field">
            <label htmlFor="idea">{t('create.ideaLabel')}</label>
            <textarea
              id="idea"
              rows={4}
              placeholder={t('create.ideaPlaceholder')}
              value={idea}
              onChange={(event) => setIdea(event.target.value)}
            />
          </div>
          <button type="button" className="btn btn--primary" disabled={running} onClick={startInterview}>
            {t('create.interview')}
          </button>
        </section>
      ) : null}

      {step === 1 && interview ? (
        <section className="card">
          <h2>{t('create.interviewTitle')}</h2>
          {interview.questions.length === 0 ? (
            <p className="muted">{t('create.interviewEmpty')}</p>
          ) : (
            <ol className="questions">
              {interview.questions.map((question) => (
                <li key={question.id} className="question">
                  <h3>{question.question}</h3>
                  <p className="question__why">
                    <span className="label">{t('create.questionWhy')}</span>
                    <span>{question.why}</span>
                  </p>
                  <div className="chips" role="group" aria-label={t('create.suggestions')}>
                    <span className="label">{t('create.suggestions')}</span>
                    {question.suggestions.map((suggestion) => (
                      <button
                        key={suggestion}
                        type="button"
                        className="chip chip--button"
                        onClick={() =>
                          setAnswers((previous) => ({ ...previous, [question.id]: suggestion }))
                        }
                      >
                        {suggestion}
                      </button>
                    ))}
                  </div>
                  <div className="field">
                    <label htmlFor={`answer-${question.id}`}>
                      {t('create.answerLabel', { question: question.question })}
                    </label>
                    <textarea
                      id={`answer-${question.id}`}
                      aria-label={t('create.answerLabel', { question: question.question })}
                      rows={2}
                      value={answers[question.id] ?? ''}
                      onChange={(event) =>
                        setAnswers((previous) => ({ ...previous, [question.id]: event.target.value }))
                      }
                    />
                  </div>
                  <button
                    type="button"
                    className="btn btn--small"
                    onClick={() => {
                      setSkipped((previous) => ({ ...previous, [question.id]: true }));
                      setAnswers((previous) => ({ ...previous, [question.id]: '' }));
                    }}
                  >
                    {t('create.skip')}
                  </button>
                  {skipped[question.id] ? <span className="chip">{t('create.skipped')}</span> : null}
                </li>
              ))}
            </ol>
          )}
          <div className="actions">
            <button type="button" className="btn" disabled={running} onClick={() => setStep(0)}>
              {t('common.back')}
            </button>
            <button
              type="button"
              className="btn btn--primary"
              disabled={running}
              onClick={() => void startProposal(interview)}
            >
              {t('create.proposalButton')}
            </button>
          </div>
        </section>
      ) : null}

      {step === 2 && proposal ? (
        <section className="card">
          <h2>{t('create.proposalTitle')}</h2>
          <div className="field">
            <label htmlFor="proposal-name">{t('create.name')}</label>
            <input
              id="proposal-name"
              value={proposal.name}
              aria-invalid={nameInvalid}
              onChange={(event) => updateProposal({ name: event.target.value })}
            />
            {nameInvalid ? (
              <p className="field__error">{t('create.nameInvalid')}</p>
            ) : (
              <p className="field__hint">{t('create.nameValid')}</p>
            )}
          </div>
          <div className="field">
            <label htmlFor="proposal-purpose">{t('create.purpose')}</label>
            <textarea
              id="proposal-purpose"
              rows={2}
              value={proposal.purpose}
              onChange={(event) => updateProposal({ purpose: event.target.value })}
            />
          </div>
          <div className="grid">
            <div className="field">
              <label htmlFor="proposal-stack">{t('create.stack')}</label>
              <input
                id="proposal-stack"
                value={proposal.stack}
                onChange={(event) => updateProposal({ stack: event.target.value })}
              />
            </div>
            <div className="field">
              <label htmlFor="proposal-level">{t('create.level')}</label>
              <input
                id="proposal-level"
                value={proposal.level}
                onChange={(event) => updateProposal({ level: event.target.value })}
              />
            </div>
            <div className="field">
              <label htmlFor="proposal-language">{t('create.language')}</label>
              <input
                id="proposal-language"
                value={proposal.language}
                onChange={(event) => updateProposal({ language: event.target.value })}
              />
            </div>
          </div>
          <div className="field">
            <span className="label">{t('create.triggers')}</span>
            <ul className="chips">
              {proposal.triggers.map((trigger) => (
                <li key={trigger} className="chip">
                  {trigger}
                  <button
                    type="button"
                    className="chip__remove"
                    aria-label={t('create.removeTrigger', { trigger })}
                    onClick={() =>
                      updateProposal({ triggers: proposal.triggers.filter((item) => item !== trigger) })
                    }
                  >
                    ×
                  </button>
                </li>
              ))}
            </ul>
            <div className="row">
              <label className="visually-hidden" htmlFor="trigger-draft">
                {t('create.triggerLabel')}
              </label>
              <input
                id="trigger-draft"
                placeholder={t('create.triggerLabel')}
                value={triggerDraft}
                onChange={(event) => setTriggerDraft(event.target.value)}
              />
              <button type="button" className="btn" onClick={addTrigger}>
                {t('create.addTrigger')}
              </button>
            </div>
          </div>
          <div className="field">
            <label htmlFor="proposal-notes">{t('create.notes')}</label>
            <textarea id="proposal-notes" rows={2} readOnly value={proposal.notes} />
          </div>
          <div className="actions">
            <button
              type="button"
              className="btn"
              disabled={running}
              onClick={() => setStep(interview && interview.questions.length > 0 ? 1 : 0)}
            >
              {interview && interview.questions.length > 0
                ? t('create.backToInterview')
                : t('common.back')}
            </button>
            <button
              type="button"
              className="btn btn--primary"
              disabled={running || nameInvalid || proposal.purpose.trim() === ''}
              onClick={generate}
            >
              {t('create.generate')}
            </button>
          </div>
        </section>
      ) : null}

      {step === 3 && proposal ? (
        <section className="card">
          <h2>{t('create.step.generate')}</h2>
          <p className="muted">{proposal.name}</p>
        </section>
      ) : null}

      {step === 4 && proposal && preview ? (
        <section className="card">
          <h2>{t('create.previewTitle')}</h2>
          {preview.shortened ? <p className="callout callout--warn">{t('create.shortened')}</p> : null}
          {preview.usage ? (
            <p className="muted">{t('create.usage', { count: preview.usage.total_tokens })}</p>
          ) : null}
          <pre className="pre" aria-label="SKILL.md">
            {preview.raw}
          </pre>
          <LintPanel lint={preview.lint} />

          {saved ? (
            <div className="success">
              <p>
                {t('create.saveTitle')}: <code>{saved.path}</code>
              </p>
              <p className="label">{t('create.reloadHint')}</p>
              <p className="reload-hint">{saved.reload_hint}</p>
            </div>
          ) : (
            <div className="actions">
              <button type="button" className="btn" disabled={saving || running} onClick={() => setStep(2)}>
                {t('create.backToProposal')}
              </button>
              <button
                type="button"
                className="btn btn--primary"
                disabled={saving || running}
                onClick={() => void save(false, false)}
              >
                {t('create.save')}
              </button>
            </div>
          )}
        </section>
      ) : null}

      <ConfirmDialog
        open={dialog === 'overwrite'}
        title={t('create.overwriteTitle')}
        confirmLabel={t('create.overwriteOk')}
        danger
        busy={saving}
        onConfirm={() => void save(true, false)}
        onCancel={() => setDialog(null)}
      >
        <p>{t('create.overwriteBody', { name: proposal?.name ?? '' })}</p>
      </ConfirmDialog>

      <ConfirmDialog
        open={dialog === 'lint'}
        title={t('create.saveAnywayTitle')}
        confirmLabel={t('create.saveAnywayOk')}
        danger
        busy={saving}
        onConfirm={() => void save(false, true)}
        onCancel={() => setDialog(null)}
      >
        <p>{t('create.saveAnywayBody')}</p>
        {conflictFindings.length > 0 ? (
          <ul className="lint__findings">
            {conflictFindings.map((finding, index) => (
              <li key={`${finding.code}-${index}`} className={`finding finding--${finding.severity}`}>
                <span className={finding.severity === 'error' ? 'chip chip--error' : 'chip chip--warn'}>
                  {finding.severity}
                </span>
                <code className="finding__code">{finding.code}</code>
                <span>{finding.message}</span>
              </li>
            ))}
          </ul>
        ) : null}
      </ConfirmDialog>
    </div>
  );
}
