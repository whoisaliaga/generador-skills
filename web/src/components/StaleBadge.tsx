import { useI18n } from '../i18n/I18nProvider';
import { ExternalLink } from '../lib/ExternalLink';
import { formatDate } from '../lib/format';
import type { StaleState, StaleStatus } from '../api/types';
import type { TranslationKey } from '../i18n';

export const STALE_LABEL: Record<StaleState, TranslationKey> = {
  unknown: 'skills.stale.unknown',
  current: 'skills.stale.current',
  outdated: 'skills.stale.outdated',
  error: 'skills.stale.error',
};

/** A stale state chip plus the outdated claims and their sources. */
export function StaleBadge({ stale }: { stale: StaleStatus }) {
  const { t, lang } = useI18n();
  const checked = formatDate(stale.checked_at, lang);
  return (
    <div className={`stale stale--${stale.state}`}>
      <span className={`chip chip--${stale.state}`}>{t(STALE_LABEL[stale.state])}</span>
      {checked !== '' ? (
        <span className="muted">{t('skills.checkedAt', { when: checked })}</span>
      ) : null}
      {stale.outdated.length > 0 ? (
        <ul className="stale__list">
          {stale.outdated.map((item) => (
            <li key={`${item.registry}-${item.subject}`}>
              <span>
                {t('skills.outdatedLine', {
                  subject: item.subject,
                  stated: item.stated,
                  latest: item.latest,
                })}
              </span>{' '}
              <ExternalLink href={item.source_url}>{t('skills.source')}</ExternalLink>
            </li>
          ))}
        </ul>
      ) : null}
    </div>
  );
}
