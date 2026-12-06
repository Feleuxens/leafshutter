import { describe, expect, it } from 'vitest';

import { copyrightLine, exposure, metadataRows } from './photo';

const photo = (metadata: Record<string, unknown>, extra: Record<string, unknown> = {}) =>
  ({ metadata, captured_date: null, captured_time: null, ...extra }) as never;

describe('photo metadata', () => {
  it('formats exposure times', () => {
    expect(exposure(0.004, 'en')).toBe('1/250 s');
    expect(exposure(2.5, 'de')).toBe('2,5 s');
  });

  it('builds rows only from fields that arrived', () => {
    const rows = metadataRows(
      photo(
        {
          camera: 'Canon EOS R7',
          aperture: 2.8,
          exposure_seconds: 0.002,
          iso: 400,
          focal_length_mm: 135,
        },
        { captured_date: '2026-10-18', captured_time: '09:01' },
      ),
      'en',
    );
    expect(rows.map((r) => r.value)).toEqual([
      'Oct 18, 2026, 09:01',
      'Canon EOS R7',
      '135 mm',
      'f/2.8 · 1/500 s · ISO 400',
    ]);
    expect(metadataRows(photo({}), 'en')).toEqual([]);
  });
});

describe('copyrightLine', () => {
  it('names the photographer once', () => {
    expect(copyrightLine({ creator: 'Anna Schmidt', notice: 'Anna Schmidt' })).toBe(
      '© Anna Schmidt',
    );
    expect(copyrightLine({ creator: 'Anna Schmidt', notice: '© 2026 anna schmidt' })).toBe(
      '© 2026 anna schmidt',
    );
    expect(copyrightLine({ creator: 'Anna', notice: 'Copyright Anna, all rights reserved' })).toBe(
      'Copyright Anna, all rights reserved',
    );
  });

  it('keeps both when they say different things', () => {
    expect(copyrightLine({ creator: 'Anna Schmidt', notice: 'All rights reserved' })).toBe(
      '© Anna Schmidt · All rights reserved',
    );
    expect(copyrightLine({ creator: 'Anna Schmidt', notice: null })).toBe('© Anna Schmidt');
    expect(copyrightLine({ creator: null, notice: '© Example Studio' })).toBe('© Example Studio');
    expect(copyrightLine({ creator: ' ', notice: '' })).toBe('');
  });
});
