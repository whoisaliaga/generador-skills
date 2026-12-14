import { describe, expect, it } from 'vitest';
import { en } from './en';
import { es } from './es';
import { detectLang, translate } from './index';

describe('i18n dictionaries', () => {
  it('have exactly the same keys in both languages', () => {
    const enKeys = Object.keys(en).sort();
    const esKeys = Object.keys(es).sort();
    expect(esKeys).toEqual(enKeys);
  });

  it('have the strings the applied and unchecked states need', () => {
    for (const key of ['update.appliedDone', 'skills.summaryUnknown'] as const) {
      expect(en[key], key).toBeTruthy();
      expect(es[key], key).toBeTruthy();
    }
  });

  it('have no empty values', () => {
    for (const [key, value] of [...Object.entries(en), ...Object.entries(es)]) {
      expect(value.trim(), key).not.toBe('');
    }
  });
});

describe('detectLang', () => {
  it('defaults to Spanish when the browser language starts with es', () => {
    expect(detectLang('es-ES')).toBe('es');
    expect(detectLang('es')).toBe('es');
    expect(detectLang('ES-ar')).toBe('es');
  });

  it('falls back to English for every other language', () => {
    expect(detectLang('en-US')).toBe('en');
    expect(detectLang('fr')).toBe('en');
    expect(detectLang(undefined)).toBe('en');
    expect(detectLang('')).toBe('en');
  });
});

describe('translate', () => {
  it('looks a key up in the requested language', () => {
    expect(translate('es', 'nav.setup')).not.toBe(translate('en', 'nav.setup'));
    expect(translate('en', 'nav.setup')).toBe(en['nav.setup']);
  });

  it('interpolates named variables and keeps unknown placeholders', () => {
    expect(translate('en', 'common.chars', { count: 12 })).toContain('12');
    expect(translate('en', 'common.chars', {})).toContain('{count}');
  });

  it('falls back to English and then to the key itself', () => {
    const missing = 'missing.key' as keyof typeof en;
    expect(translate('es', missing)).toBe(missing);
  });
});
