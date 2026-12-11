import { describe, expect, it } from 'vitest';

import { addressText, followIcon, guessLinkIcon, LINK_ICON_ORDER, LINK_ICONS } from './link-icons';

describe('link icons', () => {
  it('draws every icon, logos as one plain path', () => {
    for (const drawing of Object.values(LINK_ICONS)) {
      if (drawing.kind === 'brand') {
        expect(drawing.name).not.toBe('');
        expect(drawing.path).toMatch(/^[MmLlHhVvCcSsQqTtAaZz0-9.,\s-]+$/);
      }
    }
  });

  it('lists the general icons first, then the platforms by name', () => {
    expect(LINK_ICON_ORDER.slice(0, 4)).toEqual(['website', 'email', 'shop', 'feed']);
    expect(LINK_ICON_ORDER.slice(4, 7)).toEqual(['500px', 'behance', 'bluesky']);
    expect(LINK_ICON_ORDER).toHaveLength(Object.keys(LINK_ICONS).length);
  });

  it('suggests an icon from the address', () => {
    const cases: [string, string | undefined][] = [
      ['https://www.instagram.com/example/', 'instagram'],
      ['https://INSTAGRAM.com/example', 'instagram'],
      ['https://bsky.app/profile/example.org', 'bluesky'],
      ['https://www.threads.com/@example', 'threads'],
      ['https://flic.kr/p/abc', 'flickr'],
      ['https://youtu.be/abc', 'youtube'],
      ['https://twitter.com/example', 'x'],
      ['https://de.pinterest.com/example', 'pinterest'],
      ['https://ko-fi.com/example', 'kofi'],
      ['https://pixelfed.social/example', 'pixelfed'],
      ['https://mastodon.social/@example', 'mastodon'],
      ['https://photog.mastodon.host/@example', 'mastodon'],
      ['https://mstdn.social/@example', 'mastodon'],
      ['mailto:studio@example.org', 'email'],
      ['https://example.org/blog/feed', 'feed'],
      ['https://example.org/feed.atom', 'feed'],
      ['https://example.org/', undefined],
      ['https://notinstagram.com/', undefined],
      ['https://instagram.com.example.org/', undefined],
      ['/about', undefined],
      ['', undefined],
    ];
    for (const [url, icon] of cases) expect(guessLinkIcon(url), url).toBe(icon);
  });

  it('follows the address until someone picks another icon', () => {
    expect(followIcon(undefined, '', 'https://instagram.com/a')).toBe('instagram');
    expect(followIcon('instagram', 'https://instagram.com/a', 'https://vimeo.com/a')).toBe('vimeo');
    expect(followIcon('instagram', 'https://instagram.com/a', 'https://example.org')).toBe(
      undefined,
    );
    expect(followIcon('website', 'https://instagram.com/a', 'https://vimeo.com/a')).toBe('website');
  });

  it('shows an address without its scheme', () => {
    expect(addressText('https://anna.example/')).toBe('anna.example');
    expect(addressText('https://anna.example/photos')).toBe('anna.example/photos');
    expect(addressText('mailto:hello@anna.example')).toBe('hello@anna.example');
  });
});
