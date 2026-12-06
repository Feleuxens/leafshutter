import { describe, expect, it } from 'vitest';

import { embedScript, embedTexts } from './embed';

describe('embed script', () => {
  it('carries the count texts of every language', () => {
    const texts = embedTexts();
    expect(texts.en['photos.other']).toBe('{count} photos');
    expect(Object.keys(texts.de)).toEqual(Object.keys(texts.en));
  });

  it('is a script that compiles, with the texts in place', () => {
    const code = embedScript();
    expect(code).not.toContain('LEAFSHUTTER_TEXTS');
    expect(code).toContain('"photos.one":"{count} photo"');
    // Compiles without running.
    expect(() => new Function(code)).not.toThrow();
  });

  it('builds the page from DOM methods, never from HTML', () => {
    const code = embedScript();
    expect(code).not.toMatch(/innerHTML|outerHTML|insertAdjacentHTML|document\.write/);
  });
});
