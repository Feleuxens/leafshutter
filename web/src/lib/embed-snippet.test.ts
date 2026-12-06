import { describe, expect, it } from 'vitest';

import { embedSnippet, feedUrls, parseOrigins } from './embed-snippet';

describe('embed snippet', () => {
  it('names the number of albums and the category', () => {
    expect(embedSnippet('https://p.example', { limit: 6 })).toBe(
      '<div data-leafshutter-albums data-limit="6"></div>\n<script src="https://p.example/embed.js" async></script>',
    );
    expect(embedSnippet('https://p.example', { limit: 3, category: 'running' })).toContain(
      'data-limit="3" data-category="running"',
    );
  });

  it('gives both feeds the same choice', () => {
    expect(feedUrls('https://p.example', { limit: 4, category: 'running' })).toEqual({
      atom: 'https://p.example/feed.atom?limit=4&category=running',
      json: 'https://p.example/api/v1/feeds/albums?limit=4&category=running',
    });
  });
});

describe('allowed websites', () => {
  it('keeps the origin of each line', () => {
    expect(
      parseOrigins(
        'https://www.Example.com/\n\n  http://localhost:8000/blog/  \nhttps://www.example.com',
      ),
    ).toEqual({ list: ['https://www.example.com', 'http://localhost:8000'] });
    expect(parseOrigins('')).toEqual({ list: [] });
  });

  it('names a line that is not a website', () => {
    expect(parseOrigins('https://ok.example\nwww.example.com')).toEqual({
      invalid: 'www.example.com',
    });
    expect(parseOrigins('ftp://files.example')).toEqual({ invalid: 'ftp://files.example' });
  });
});
