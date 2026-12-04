import { describe, expect, it } from 'vitest';

import { richText } from './richtext';

describe('intro text', () => {
  it('keeps line breaks and turns addresses into links', () => {
    expect(
      richText(
        'Sports and events.\nSee [my website](https://example.org/about), or https://example.org.',
      ),
    ).toEqual([
      { text: 'Sports and events.' },
      { br: true },
      { text: 'See ' },
      { text: 'my website', href: 'https://example.org/about', external: true },
      { text: ', or ' },
      { text: 'https://example.org', href: 'https://example.org', external: true },
      { text: '.' },
    ]);
  });

  it('allows paths on the site and nothing else', () => {
    expect(richText('[Albums](/a/news)')).toEqual([
      { text: 'Albums', href: '/a/news', external: false },
    ]);
    for (const bad of [
      '[x](javascript:alert(1))',
      '<b>bold</b>',
      '[x](//evil.example)',
      '[x](data:text/html,hi)',
    ]) {
      expect(
        richText(bad).every((p) => !('href' in p)),
        bad,
      ).toBe(true);
    }
  });
});
