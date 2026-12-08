import { describe, expect, it } from 'vitest';

import { inLanguage, markdownText, renderMarkdown } from './markdown';

describe('page markdown', () => {
  it('renders Markdown with headings below the page title', () => {
    const html = renderMarkdown('# Contact\n\nWrite to **me**.\n\n## Address');
    expect(html).toContain('<h2>Contact</h2>');
    expect(html).toContain('<h3>Address</h3>');
    expect(html).toContain('<strong>me</strong>');
  });

  it('shows raw HTML as text', () => {
    const html = renderMarkdown('<script>alert(1)</script>\n\n<img src=x onerror=alert(1)>');
    expect(html).not.toContain('<script');
    expect(html).not.toContain('<img');
    expect(html).toContain('&lt;script&gt;');
  });

  it('links only to safe addresses', () => {
    expect(renderMarkdown('[a](javascript:alert(1))')).not.toContain('href');
    expect(renderMarkdown('[a](data:text/html,x)')).not.toContain('href');
    expect(renderMarkdown('[a](//evil.example)')).not.toContain('href');
    expect(renderMarkdown('[a](/p/privacy)')).toContain('href="/p/privacy"');
    expect(renderMarkdown('[a](mailto:me@example.com)')).toContain('href="mailto:');
    const external = renderMarkdown('[a](https://example.com)');
    expect(external).toContain('rel="nofollow noopener noreferrer"');
  });

  it('picks the visitor’s language, then the site’s, then any', () => {
    const texts = { de: 'Impressum', en: 'Legal notice' };
    expect(inLanguage(texts, 'de', 'en')).toBe('Impressum');
    expect(inLanguage({ en: 'Legal notice' }, 'de', 'en')).toBe('Legal notice');
    expect(inLanguage({ de: 'Impressum' }, 'fr', 'en')).toBe('Impressum');
    expect(inLanguage({}, 'en', 'en')).toBe('');
  });

  it('gives the plain text for link previews', () => {
    expect(markdownText('# Hi\n\nSee [this](/p/a) & <b>that</b>.')).toBe(
      'Hi See this & <b>that</b>.',
    );
  });
});
