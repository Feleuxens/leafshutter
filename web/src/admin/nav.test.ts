import { describe, expect, it } from 'vitest';

import { currentItem, navFor, safeNext, settingsHome } from './nav';

const hrefs = (role: Parameters<typeof navFor>[0]) => navFor(role).map((item) => item.href);

describe('settings navigation', () => {
  it('shows each role only what it may use', () => {
    expect(hrefs('viewer')).toEqual(['/settings/profile', '/settings/shared']);
    expect(hrefs('editor')).toEqual([
      '/settings/profile',
      '/settings/albums',
      '/settings/shared',
      '/settings/upload',
      '/settings/trash',
    ]);
    expect(hrefs('admin')).toContain('/settings/users');
    expect(hrefs('admin')).toContain('/settings/server');
    expect(hrefs('editor')).not.toContain('/settings/site');
  });

  it('puts the personal sections first and administration last', () => {
    const groups = navFor('owner').map((item) => item.group);
    expect(groups.indexOf('admin')).toBeGreaterThan(groups.lastIndexOf('personal'));
  });

  it('finds the current section', () => {
    expect(currentItem('/settings/albums/abc')).toBe('/settings/albums');
    expect(currentItem('/settings/upload/')).toBe('/settings/upload');
    expect(currentItem('/a/race')).toBeUndefined();
  });

  it('leads /settings to albums or the profile', () => {
    expect(settingsHome('editor')).toBe('/settings/albums');
    expect(settingsHome('viewer')).toBe('/settings/profile');
  });
});

describe('safeNext', () => {
  it('returns to any page of this site', () => {
    expect(safeNext('/a/race~secret/abc?x=1')).toBe('/a/race~secret/abc?x=1');
    expect(safeNext('/settings/albums')).toBe('/settings/albums');
  });

  it('never leads to another site or back to the login', () => {
    for (const next of [
      null,
      '',
      'https://evil.example',
      '//evil.example',
      '/\\evil.example',
      '/login?next=/x',
    ]) {
      expect(safeNext(next)).toBe('/');
    }
  });
});
