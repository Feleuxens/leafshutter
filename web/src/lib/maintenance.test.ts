import { describe, expect, it } from 'vitest';

import { maintenanceFor } from './maintenance';

describe('maintenance mode for pages', () => {
  it('changes nothing while it is off', () => {
    expect(maintenanceFor(false, undefined, '/a/stadtlauf')).toBe('site');
  });

  it('shows visitors and viewers the maintenance page', () => {
    for (const path of ['/', '/a/stadtlauf', '/a/stadtlauf/AbCdEfGhIj', '/search', '/feed.atom']) {
      expect(maintenanceFor(true, undefined, path)).toBe('page');
      expect(maintenanceFor(true, 'viewer', path)).toBe('page');
    }
  });

  it('keeps signing in, invitations, resets and the settings open', () => {
    for (const path of [
      '/login',
      '/forgot-password',
      '/reset-password/abc',
      '/invite/abc',
      '/settings/profile',
      '/maintenance',
    ]) {
      expect(maintenanceFor(true, undefined, path)).toBe('site');
    }
  });

  it('shows editors and admins the site with a banner', () => {
    for (const role of ['editor', 'admin', 'owner'] as const) {
      expect(maintenanceFor(true, role, '/a/stadtlauf')).toBe('banner');
    }
  });
});
