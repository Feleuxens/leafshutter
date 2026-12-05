import { describe, expect, it } from 'vitest';

import { categoryDescription, categoryName } from './categories';

describe('categoryName', () => {
  it('prefers the language, then English, then any name', () => {
    expect(categoryName({ en: 'Running', de: 'Laufen' }, 'de')).toBe('Laufen');
    expect(categoryName({ en: 'Running' }, 'de')).toBe('Running');
    expect(categoryName({ de: 'Laufen' }, 'en')).toBe('Laufen');
    expect(categoryName({}, 'en')).toBe('');
  });

  it('gives no description in another language than English as fallback', () => {
    expect(categoryDescription({ de: 'Straße' }, 'en')).toBe('');
    expect(categoryDescription({ en: 'Road' }, 'de')).toBe('Road');
  });
});
