import { describe, expect, it } from 'vitest';

import {
  exifDate,
  formatBytes,
  hasGainMap,
  storedDuplicateMode,
  summarize,
  wanted,
  type Entry,
} from './upload';

const entry = (status: Entry['status'], size: number, sent = 0): Entry => ({
  key: status + size,
  album: 'a',
  name: 'x.jpg',
  size,
  status,
  sent,
});

describe('upload queue', () => {
  it('sums up a batch', () => {
    const s = summarize([
      entry('done', 100),
      entry('uploading', 100, 50),
      entry('waiting', 200),
      entry('error', 100),
    ]);
    expect(s.files).toBe(4);
    expect(s.counts).toMatchObject({ done: 1, uploading: 1, waiting: 1, error: 1, processing: 0 });
    expect(s.progress).toBeCloseTo(250 / 500);
    expect(s.busy).toBe(true);
    expect(summarize([entry('processing', 0), entry('duplicate', 10)]).busy).toBe(false);
    expect(summarize([]).progress).toBe(0);
    expect(summarize([entry('checking', 10), entry('done', 10)]).busy).toBe(true);
  });

  it('remembers only where to check for duplicates', () => {
    expect(storedDuplicateMode('browser')).toBe('browser');
    expect(storedDuplicateMode('server')).toBe('server');
    expect(storedDuplicateMode('add')).toBeUndefined();
    expect(storedDuplicateMode(null)).toBeUndefined();
    expect(storedDuplicateMode('nonsense')).toBeUndefined();
  });

  it('leaves out hidden files from folders', () => {
    expect(wanted('Event/IMG_1.jpg')).toBe(true);
    expect(wanted('Event/.DS_Store')).toBe(false);
    expect(wanted('Thumbs.db')).toBe(false);
  });

  it('reads EXIF dates', () => {
    expect(exifDate('2026:10:18 09:01:58')).toBe('2026-10-18T09:01:58');
    expect(exifDate('0000:00:00 00:00:00')).toBeUndefined();
    expect(exifDate(new Date())).toBeUndefined();
  });

  it('spots gain maps', () => {
    const bytes = (s: string) => new TextEncoder().encode(s);
    expect(hasGainMap(bytes('...<x hdrgm:Version="1.0"/>...'))).toBe(true);
    expect(hasGainMap(bytes('urn:com:apple:photo:2020:aux:hdrgainmap'))).toBe(true);
    expect(hasGainMap(bytes('plain jpeg'))).toBe(false);
  });

  it('formats sizes', () => {
    expect(formatBytes(1_200_000_000, 'en')).toBe('1.2 GB');
    expect(formatBytes(1_200_000_000, 'de')).toBe('1,2 GB');
    expect(formatBytes(512, 'en')).toBe('512 B');
  });
});
