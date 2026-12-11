import { describe, expect, it } from 'vitest';

import { zoneOptions } from './time-zones';

describe('time zones', () => {
  it('offers only the chosen zone before the list is known', () => {
    expect(zoneOptions([], 'Europe/Berlin')).toEqual(['Europe/Berlin']);
    expect(zoneOptions([], '')).toEqual([]);
    expect(zoneOptions([], undefined)).toEqual([]);
  });

  it('keeps a chosen zone the browser does not know', () => {
    expect(zoneOptions(['Europe/Kyiv'], 'Europe/Kiev')).toEqual(['Europe/Kiev', 'Europe/Kyiv']);
    expect(zoneOptions(['Europe/Berlin', 'UTC'], 'UTC')).toEqual(['Europe/Berlin', 'UTC']);
  });
});
