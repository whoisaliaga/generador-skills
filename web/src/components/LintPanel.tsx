import { useI18n } from '../i18n/I18nProvider';
import type { Lint } from '../api/types';

/** Counts plus the individual findings; `findings` is optional in the contract. */
export function LintPanel({ lint }: { lint: Lint }) {
  const { t } = useI18n();
  const findings = lint.findings ?? [];
  return (
    <section className="lint" aria-label={t('create.lintTitle')}>
      <h3 className="lint__title">{t('create.lintTitle')}</h3>
      <div className="lint__counts">
        <span className={lint.errors > 0 ? 'chip chip--error' : 'chip'}>
          {t('common.errors', { count: lint.errors })}
        </span>
        <span className={lint.warnings > 0 ? 'chip chip--warn' : 'chip'}>
          {t('common.warnings', { count: lint.warnings })}
        </span>
        <span className="chip">{t('common.tokens', { count: lint.tokens })}</span>
      </div>
      {findings.length === 0 ? (
        <p className="muted">{t('skills.detail.noFindings')}</p>
      ) : (
        <ul className="lint__findings">
          {findings.map((finding, index) => (
            <li key={`${finding.code}-${index}`} className={`finding finding--${finding.severity}`}>
              <span className={finding.severity === 'error' ? 'chip chip--error' : 'chip chip--warn'}>
                {finding.severity}
              </span>
              <code className="finding__code">{finding.code}</code>
              <span>{finding.message}</span>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
