import { ApiError, reportUnauthorized } from '../api/client';
import type { TranslationKey, Vars } from '../i18n';

export type Translate = (key: TranslationKey, vars?: Vars) => string;

/**
 * One place that turns an API failure into a visible, localized sentence.
 * A 401 is also reported once to the shell, which swaps in the printed-link screen.
 */
export function errorText(error: unknown, t: Translate): string {
  if (error instanceof ApiError) {
    if (error.code === 'unauthorized') {
      reportUnauthorized(error);
      return t('errors.unauthorized');
    }
    if (error.code === 'busy') return t('errors.busy');
    if (error.code === 'network') return t('errors.network');
    if (error.code === 'not_configured') return t('errors.notConfigured');
    if (error.code === 'not_found') return t('errors.notFound');
    // The contract says server messages are human text: show them as they are.
    return error.message;
  }
  if (error instanceof Error) return t('errors.generic', { message: error.message });
  return t('errors.generic', { message: String(error) });
}
