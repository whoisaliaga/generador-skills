import { useI18n } from '../i18n/I18nProvider';
import type { ProgressMessage } from '../api/types';

interface Props {
  messages: ProgressMessage[];
  running: boolean;
  onCancel?: () => void;
}

/**
 * Job progress. The list is an aria-live region so screen readers announce
 * every server message; the UI never blocks on the job.
 */
export function JobProgress({ messages, running, onCancel }: Props) {
  const { t } = useI18n();
  return (
    <div className="job" aria-busy={running}>
      <div className="job__head">
        <span className={running ? 'chip chip--busy' : 'chip'}>{running ? t('job.running') : t('job.done')}</span>
        {running && onCancel ? (
          <button type="button" className="btn btn--small" onClick={onCancel}>
            {t('job.cancel')}
          </button>
        ) : null}
      </div>
      <ul className="job__log" aria-live="polite" aria-label={t('job.progressLabel')}>
        {messages.map((message, index) => (
          <li key={`${message.at}-${index}`}>{message.message}</li>
        ))}
      </ul>
    </div>
  );
}
