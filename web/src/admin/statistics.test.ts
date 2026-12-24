import { describe, expect, it } from 'vitest';

import { messages } from '../i18n';
import { changeText, GROUPS } from './statistics';

describe('changeText', () => {
  it('compares with the period before', () => {
    expect(changeText('en', '30d', 150, 100)).toBe('+50% vs. the 30 days before');
    expect(changeText('en', '12m', 50, 100)).toBe('-50% vs. a year earlier');
    expect(changeText('en', '30d', 100, 100)).toBe('0% vs. the 30 days before');
  });
  it('gives no percentage when there was nothing before', () => {
    expect(changeText('en', '30d', 5, 0)).toBe('None in the 30 days before');
  });
});

describe('GROUPS', () => {
  it('names every number once, in both languages', () => {
    const kinds = Object.values(GROUPS).flat();
    expect(new Set(kinds).size).toBe(14);
    expect(kinds).toHaveLength(14);
    for (const kind of kinds) {
      for (const texts of Object.values(messages)) expect(texts).toHaveProperty([`counts.${kind}`]);
    }
  });
});
