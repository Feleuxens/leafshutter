import { describe, expect, it } from 'vitest';

import { FIELDS, REMOVALS, normalizedRemovals, removalParam, toggled } from './metadata';

describe('metadata choices', () => {
  it('keeps the screen order when fields are added', () => {
    expect(toggled(FIELDS, ['iso', 'camera'], 'lens', true)).toEqual(['camera', 'lens', 'iso']);
    expect(toggled(FIELDS, ['camera', 'lens'], 'camera', false)).toEqual(['lens']);
  });

  it('lets everything stand for all groups', () => {
    expect(normalizedRemovals(['software', 'everything', 'gps_position'])).toEqual(['everything']);
    expect(normalizedRemovals(['software', 'gps_position'])).toEqual(['gps_position', 'software']);
    expect(removalParam(toggled(REMOVALS, [], 'serial_numbers', true))).toBe('serial_numbers');
    expect(removalParam([])).toBe('');
  });
});
