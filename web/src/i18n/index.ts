import { en } from './en';
import { es } from './es';

export type Lang = 'en' | 'es';
export type TranslationKey = keyof typeof en;
export type Dict = Record<TranslationKey, string>;
export type Vars = Record<string, string | number>;

export { en, es };

const DICTS: Record<Lang, Dict> = { en, es };

/** Spanish when the browser prefers it, English otherwise. */
export function detectLang(language?: string): Lang {
  return typeof language === 'string' && language.toLowerCase().startsWith('es') ? 'es' : 'en';
}

/** Look up a key, interpolate `{name}` variables and fall back to English then the key. */
export function translate(lang: Lang, key: TranslationKey, vars?: Vars): string {
  const dict = DICTS[lang] ?? en;
  let value: string =
    dict[key] ?? en[key] ?? (key as string);
  if (vars) {
    for (const [name, replacement] of Object.entries(vars)) {
      value = value.split(`{${name}}`).join(String(replacement));
    }
  }
  return value;
}
