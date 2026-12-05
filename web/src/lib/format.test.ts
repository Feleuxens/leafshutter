import { describe, expect, it } from 'vitest';

import type { Album } from '../admin/albums';
import { albumDate, formatBytes, formatDuration } from './format';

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

describe('albumDate', () => {
  const album = (fields: Partial<Album>) =>
    ({ photo_count: 0, video_count: 0, ...fields }) as Album;
  const captured = { first_capture: '2026-10-18T09:00:00Z', last_capture: '2026-10-19T10:00:00Z' };

  it('shows the capture range, numeric or short', () => {
    expect(albumDate(album(captured), 'de')).toMatch(/^18\.\s?–\s?19\.10\.2026$/);
    expect(albumDate(album(captured), 'en', 'short')).toMatch(/^Oct 18\s–\s19, 2026$/);
  });

  it('prefers the event date over capture times', () => {
    const both = album({ ...captured, event_date: '2026-09-21' });
    expect(albumDate(both, 'en', 'short')).toBe('Sep 21, 2026');
    expect(albumDate(both, 'de')).toBe('21.09.2026');
  });

  it('counts days in UTC, so a day is one day everywhere', () => {
    const late = album({
      first_capture: '2026-10-18T23:30:00Z',
      last_capture: '2026-10-18T23:50:00Z',
    });
    expect(albumDate(late, 'en', 'short')).toBe('Oct 18, 2026');
    expect(albumDate(album({}), 'en')).toBe('');
  });
});

describe('formatDuration', () => {
  it('writes minutes and seconds, and hours when there are any', () => {
    expect(formatDuration(0)).toBe('0:00');
    expect(formatDuration(7.4)).toBe('0:07');
    expect(formatDuration(59.6)).toBe('1:00');
    expect(formatDuration(725)).toBe('12:05');
    expect(formatDuration(3723)).toBe('1:02:03');
  });
});
