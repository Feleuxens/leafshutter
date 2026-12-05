import { describe, expect, it } from 'vitest';

import { noticeFrom, noticeText } from './notice';

describe('notices', () => {
  it('reads error bodies and plain text', () => {
    expect(
      noticeFrom('{"error":"too_large","message":"Too large","params":{"limit":"1"}}'),
    ).toEqual({
      code: 'too_large',
      message: 'Too large',
      params: { limit: '1' },
    });
    expect(noticeFrom('{"status":"rejected","reason":"Too large"}')?.message).toBe('Too large');
    expect(noticeFrom('upload too large')).toEqual({ message: 'upload too large' });
    expect(noticeFrom('')).toBeUndefined();
  });

  it('translates known codes and falls back to the English message', () => {
    const big = {
      code: 'too_large',
      message: 'a.mov is larger than the limit of 5 MB for videos',
      params: { filename: 'a.mov', limit: '5', kind: 'video' },
    };
    expect(noticeText('de', big)).toBe('a.mov ist größer als die Grenze von 5 MB für Videos.');
    expect(noticeText('de', { code: 'something_new', message: 'As written' })).toBe('As written');
    expect(noticeText('en', { message: 'No code' })).toBe('No code');
  });
});
