import { describe, expect, it } from 'vitest';

import { currentItem, navFor, safeNext } from './nav';

describe('admin navigation', () => {
  it('shows each role only what it may use', () => {
    const hrefs = (role: Parameters<typeof navFor>[0]) => navFor(role).map((i) => i.href);
    expect(hrefs('viewer')).toEqual(['/admin', '/admin/profile']);
    expect(hrefs('editor')).toEqual([
      '/admin',
      '/admin/albums',
      '/admin/upload',
      '/admin/trash',
      '/admin/profile',
    ]);
    expect(hrefs('admin')).toEqual(hrefs('owner'));
    expect(hrefs('admin')).toContain('/admin/settings');
    expect(hrefs('editor')).not.toContain('/admin/settings');
    expect(hrefs('admin')).toContain('/admin/users');
    expect(hrefs('editor')).not.toContain('/admin/users');
  });

  it('marks the current item', () => {
    expect(currentItem('/admin')).toBe('/admin');
    expect(currentItem('/admin/albums/abc')).toBe('/admin/albums');
    expect(currentItem('/admin/upload/')).toBe('/admin/upload');
  });

  it('only returns to admin pages after signing in', () => {
    expect(safeNext('/admin/albums?q=x')).toBe('/admin/albums?q=x');
    for (const bad of [
      null,
      '',
      '/',
      '//evil.example/admin',
      'https://evil.example/admin',
      '/admin\\@evil',
      '/adminx/../x',
    ]) {
      expect(safeNext(bad), String(bad)).toMatch(/^\/admin/);
      expect(safeNext(bad)).not.toContain('evil');
    }
    expect(safeNext('/adminx/../x')).toBe('/admin');
  });
});
