import { describe, expect, it } from 'vitest';

import de from './de.json';
import en from './en.json';
import { pickLanguage, t } from './index';

describe('translations', () => {
  it('have the same keys in every language', () => {
    expect(Object.keys(de).sort()).toEqual(Object.keys(en).sort());
  });

  it('have no empty texts', () => {
    for (const text of [...Object.values(en), ...Object.values(de)]) {
      expect(text.trim()).not.toBe('');
    }
  });
});

describe('pickLanguage', () => {
  it('follows the browser preference', () => {
    expect(pickLanguage('de-DE,de;q=0.9,en;q=0.8')).toBe('de');
    expect(pickLanguage('fr-FR, en;q=0.5, de;q=0.7')).toBe('de');
    expect(pickLanguage('en-GB')).toBe('en');
  });

  it('falls back when nothing matches', () => {
    expect(pickLanguage('fr, it')).toBe('en');
    expect(pickLanguage(null, 'de')).toBe('de');
    expect(pickLanguage('de;q=0')).toBe('en');
  });
});

describe('t', () => {
  it('fills placeholders', () => {
    expect(t('en', 'badge.video', { duration: '0:42' })).toBe('Video, 0:42');
    expect(t('de', 'nav.search')).toBe('Suche');
  });

  it('keeps placeholders without a value', () => {
    expect(t('en', 'badge.video')).toBe('Video, {duration}');
  });
});
