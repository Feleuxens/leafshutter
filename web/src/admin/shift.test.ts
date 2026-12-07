import { describe, expect, it } from 'vitest';

import { formatShift, MAX_SHIFT_SECONDS, shiftSeconds } from './shift';

describe('capture time shifts', () => {
  it('adds up the fields with the chosen direction', () => {
    expect(shiftSeconds(true, '1', '5', '')).toBe(3900);
    expect(shiftSeconds(false, '', '', '30')).toBe(-30);
    expect(shiftSeconds(true, '9', '0', '0')).toBe(32_400);
  });

  it('refuses nothing, fractions, negatives and too much', () => {
    expect(shiftSeconds(true, '', '', '')).toBeUndefined();
    expect(shiftSeconds(true, '1.5', '', '')).toBeUndefined();
    expect(shiftSeconds(true, '-1', '', '')).toBeUndefined();
    expect(shiftSeconds(true, String(MAX_SHIFT_SECONDS / 3600 + 1), '', '')).toBeUndefined();
  });

  it('reads as signed hours, minutes and seconds', () => {
    expect(formatShift(3900)).toBe('+1:05:00');
    expect(formatShift(-30)).toBe('−0:00:30');
  });
});
