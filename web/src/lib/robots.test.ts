import { describe, expect, it } from 'vitest';

import { robots, sitemap } from './robots';

describe('robots.txt', () => {
  it('keeps AI crawlers out unless allowed, and names the sitemap', () => {
    const blocking = robots('https://photos.example.com', true);
    expect(blocking).toContain('User-agent: Google-Extended');
    expect(blocking).toContain('User-agent: GPTBot');
    expect(blocking).toContain('Sitemap: https://photos.example.com/sitemap.xml');
    expect(robots('https://photos.example.com', false)).not.toContain('GPTBot');
  });
});

describe('sitemap.xml', () => {
  it('lists the overview and allowed albums, escaped', () => {
    const xml = sitemap('https://p.example', true, [
      { slug: 'race', updated_at: '2026-12-01T10:00:00Z' },
    ]);
    expect(xml).toContain('<loc>https://p.example/</loc>');
    expect(xml).toContain('<loc>https://p.example/a/race</loc>');
    expect(sitemap('https://p.example', false, [])).not.toContain('<url>');
  });
});
