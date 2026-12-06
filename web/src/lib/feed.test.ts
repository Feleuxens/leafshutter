import { describe, expect, it } from 'vitest';

import { atom, feedQuery, type AlbumFeed } from './feed';

const feed: AlbumFeed = {
  title: 'Photos & more',
  url: '/',
  albums: [
    {
      id: 'race',
      title: 'Race <2026>',
      description: 'Start\nand finish',
      url: '/a/race',
      date: '2026-05-01',
      updated_at: '2026-05-02T10:00:00Z',
      photo_count: 12,
      video_count: 1,
      cover: {
        url: '/media/key/1-1/preview.jpeg',
        width: 800,
        height: 600,
        placeholder: null,
        sources: [],
      },
    },
    {
      id: 'empty',
      title: 'Empty',
      description: '',
      url: 'https://p.example/a/empty',
      date: '2026-04-01',
      updated_at: '2026-06-01T10:00:00Z',
      photo_count: 0,
      video_count: 0,
      cover: null,
    },
  ],
};

describe('Atom feed', () => {
  const xml = atom(feed, 'https://p.example', 'https://p.example/feed.atom', {
    counts: (a) => `${a.photo_count} photos`,
  });

  it('links albums and covers with absolute addresses', () => {
    expect(xml).toContain(
      '<link rel="alternate" type="text/html" href="https://p.example/a/race"/>',
    );
    expect(xml).toContain(
      '<link rel="enclosure" type="image/jpeg" href="https://p.example/media/key/1-1/preview.jpeg"/>',
    );
    expect(xml).toContain('<link rel="alternate" type="text/html" href="https://p.example/"/>');
    expect(xml).toContain('<id>https://p.example/a/empty</id>');
  });

  it('escapes titles and HTML content', () => {
    expect(xml).toContain('<title>Race &#60;2026&#62;</title>');
    expect(xml).toContain('<title>Photos &#38; more</title>');
    expect(xml).not.toContain('<img');
    expect(xml).toContain('&#60;img src=&#34;https://p.example/media/key/1-1/preview.jpeg&#34;');
  });

  it('is as new as its newest album', () => {
    expect(xml).toContain('  <updated>2026-06-01T10:00:00Z</updated>');
    expect(xml).toContain('<published>2026-05-01T00:00:00Z</published>');
  });
});

describe('feed query', () => {
  it('passes on a valid number and category, and nothing else', () => {
    expect(feedQuery(new URLSearchParams('limit=6&category=running'))).toEqual({
      limit: 6,
      category: 'running',
    });
    expect(feedQuery(new URLSearchParams('limit=0'))).toEqual({});
    expect(feedQuery(new URLSearchParams('limit=51&category=../x'))).toEqual({});
    expect(feedQuery(new URLSearchParams('limit=2.5'))).toEqual({});
  });
});
