import type { Lang } from '../i18n';

/** `checked_at` is a unix timestamp in seconds; null means "never". */
export function formatDate(seconds: number | null | undefined, lang: Lang): string {
  if (typeof seconds !== 'number' || !Number.isFinite(seconds) || seconds <= 0) return '';
  try {
    return new Intl.DateTimeFormat(lang === 'es' ? 'es' : 'en', {
      dateStyle: 'medium',
      timeStyle: 'short',
    }).format(new Date(seconds * 1000));
  } catch {
    return new Date(seconds * 1000).toISOString();
  }
}
