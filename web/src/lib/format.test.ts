import { describe, expect, it } from 'vitest';

import { formatBytes } from './format';

describe('formatBytes', () => {
  it('picks a decimal unit', () => {
    expect(formatBytes(0, 'en')).toBe('0 byte');
    expect(formatBytes(820_000, 'en')).toBe('820 kB');
    expect(formatBytes(3_400_000_000, 'en')).toBe('3.4 GB');
    expect(formatBytes(-5, 'en')).toBe('0 byte');
  });

  it('writes numbers the way the language does', () => {
    // German puts a non-breaking space before the unit.
    expect(formatBytes(3_400_000_000, 'de').replace('\u00a0', ' ')).toBe('3,4 GB');
  });
});
