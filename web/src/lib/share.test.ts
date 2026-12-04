import { describe, expect, it } from 'vitest';

import { absolute, publicOrigin, summary } from './share';

describe('link previews', () => {
  it('prefers the configured address over the request', () => {
    expect(publicOrigin('https://photos.example.com/', new URL('http://evil.example/a'))).toBe(
      'https://photos.example.com',
    );
    expect(publicOrigin(undefined, new URL('http://localhost:4321/a/x'))).toBe(
      'http://localhost:4321',
    );
    expect(absolute('https://p.example', '/a/x~secret/abc')).toBe(
      'https://p.example/a/x~secret/abc',
    );
  });

  it('keeps descriptions short and on one line', () => {
    expect(summary('Line one\n\nline   two')).toBe('Line one line two');
    expect(summary('x'.repeat(300))).toHaveLength(200);
  });
});
