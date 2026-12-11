import { describe, expect, it } from 'vitest';

import { allowsWasm, contentSecurityPolicy, externalOrigins, loadsCustomCode } from './custom-code';

const none = {
  scripts: [],
  styles: [],
  images: [],
  fonts: [],
  connections: [],
  frames: [],
  media: [],
};

describe('custom code', () => {
  it('loads on public pages only', () => {
    for (const path of ['/', '/a/race', '/a/race/AbCdEfGhIj', '/search', '/u/anna', '/c/sport']) {
      expect(loadsCustomCode(path), path).toBe(true);
    }
    for (const path of [
      '/settings',
      '/settings/site',
      '/login',
      '/invite/abc',
      '/reset-password/abc',
      '/forgot-password',
      '/setup',
      '/maintenance',
    ]) {
      expect(loadsCustomCode(path), path).toBe(false);
    }
    expect(loadsCustomCode('/settingsx')).toBe(true);
  });

  it('keeps the strict policy without sources', () => {
    const strict = contentSecurityPolicy();
    expect(strict).toContain("script-src 'self' 'unsafe-inline';");
    expect(strict).toContain("frame-ancestors 'self'");
    expect(strict).not.toContain('https:');
    expect(contentSecurityPolicy(none)).toBe(strict);
  });

  it('allows WebAssembly on the upload page only, and never eval', () => {
    expect(allowsWasm('/settings/upload')).toBe(true);
    expect(allowsWasm('/settings/upload/')).toBe(true);
    for (const path of ['/', '/settings', '/settings/site', '/settings/uploads', '/a/upload']) {
      expect(allowsWasm(path), path).toBe(false);
    }
    const policy = contentSecurityPolicy(undefined, { wasm: true });
    expect(policy).toContain("script-src 'self' 'unsafe-inline' 'wasm-unsafe-eval';");
    expect(policy).not.toContain("'unsafe-eval'");
    expect(contentSecurityPolicy()).not.toContain('wasm');
  });

  it('adds each origin to its own directive only', () => {
    const policy = contentSecurityPolicy({
      ...none,
      scripts: ['https://stats.example.com'],
      images: ['https://*.cdn.example.com', 'https://stats.example.com'],
      frames: ['https://video.example.com'],
    });
    expect(policy).toContain("script-src 'self' 'unsafe-inline' https://stats.example.com;");
    expect(policy).toContain(
      "img-src 'self' data: blob: https://*.cdn.example.com https://stats.example.com;",
    );
    expect(policy).toContain("frame-src 'self' https://video.example.com;");
    expect(policy).toContain("connect-src 'self';");
  });

  it('ignores anything that is not an HTTPS origin', () => {
    const policy = contentSecurityPolicy({
      ...none,
      scripts: ["'unsafe-eval'", 'http://example.com', '*', 'https://ok.example.com; img-src *'],
    });
    expect(policy).toContain("script-src 'self' 'unsafe-inline';");
  });

  it('lists every external origin once', () => {
    expect(
      externalOrigins({
        ...none,
        scripts: ['https://b.example.com'],
        images: ['https://a.example.com', 'https://b.example.com'],
      }),
    ).toEqual(['https://a.example.com', 'https://b.example.com']);
  });
});
