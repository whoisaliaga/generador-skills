import { useI18n } from '../i18n/I18nProvider';
import type { DiffLine } from '../api/types';

const MARKERS: Record<DiffLine['kind'], string> = {
  same: ' ',
  removed: '-',
  added: '+',
};

/** A diff is data, never markup: every line is rendered as a text node. */
export function DiffView({ lines }: { lines: DiffLine[] }) {
  const { t } = useI18n();
  return (
    <section className="diff" aria-label={t('update.diffTitle')}>
      <h3 className="diff__title">{t('update.diffTitle')}</h3>
      <ol className="diff__lines">
        {lines.map((line, index) => (
          <li key={`${index}-${line.kind}`} className={`diff-line diff-line--${line.kind}`}>
            <span className="diff-line__marker" aria-hidden="true">
              {MARKERS[line.kind]}
            </span>
            <span className="visually-hidden">
              {line.kind === 'removed'
                ? t('update.diffRemoved')
                : line.kind === 'added'
                  ? t('update.diffAdded')
                  : t('update.diffSame')}
            </span>
            <code>{line.text}</code>
          </li>
        ))}
      </ol>
    </section>
  );
}
