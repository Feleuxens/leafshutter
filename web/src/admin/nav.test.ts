import { describe, expect, it } from 'vitest';

import { adminSections, currentItem, navFor, safeNext, settingsHome } from './nav';

const hrefs = (role: Parameters<typeof navFor>[0]) => navFor(role).map((item) => item.href);

describe('settings navigation', () => {
  it('shows each role only what it may use', () => {
    expect(hrefs('viewer')).toEqual(['/settings/profile', '/settings/shared']);
    expect(hrefs('editor')).toEqual([
      '/settings/profile',
      '/settings/albums',
      '/settings/without-album',
      '/settings/shared',
      '/settings/upload',
      '/settings/trash',
    ]);
    expect(hrefs('admin')).toContain('/settings/users');
    expect(hrefs('admin')).toContain('/settings/server');
    expect(hrefs('editor')).not.toContain('/settings/site');
  });

  it('shows removal requests only to those who handle them', () => {
    expect(hrefs('admin')).not.toContain('/settings/removal-requests');
    expect(navFor('admin', true).map((item) => item.href)).toContain('/settings/removal-requests');
    expect(navFor('editor', true).map((item) => item.href)).toContain('/settings/removal-requests');
    expect(navFor('viewer', true).map((item) => item.href)).not.toContain(
      '/settings/removal-requests',
    );
  });

  it('puts the personal sections first and administration last', () => {
    const groups = navFor('owner').map((item) => item.group);
    expect(groups.indexOf('admin')).toBeGreaterThan(groups.lastIndexOf('personal'));
  });

  it('folds every admin section into exactly one group', () => {
    const admin = navFor('owner').filter((item) => item.group === 'admin');
    const grouped = adminSections(admin).flatMap((group) => group.items);
    expect(grouped).toHaveLength(admin.length);
    expect(new Set(grouped).size).toBe(admin.length);
    expect(adminSections(admin).map((group) => group.section)).toEqual([
      'website',
      'content',
      'system',
    ]);
    expect(adminSections(navFor('editor'))).toEqual([]);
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
