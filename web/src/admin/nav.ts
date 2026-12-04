// The admin navigation: which items exist, and which a role may see.
import type { MessageKey } from '../i18n';

export type Role = 'owner' | 'admin' | 'editor' | 'viewer';

export interface NavItem {
  href: string;
  label: MessageKey;
  /** The lowest role that may use the item. */
  minimum: Role;
  /** `personal`: the user's own work, at the top. `admin`: the instance, at
   * the bottom under "Administration". */
  group: 'personal' | 'admin';
  /** The item's screen exists. Items appear as their features are built. */
  ready: boolean;
}

const RANK: Record<Role, number> = { viewer: 0, editor: 1, admin: 2, owner: 3 };

export const NAV: readonly NavItem[] = [
  {
    href: '/settings/profile',
    label: 'admin.nav.profile',
    minimum: 'viewer',
    group: 'personal',
    ready: true,
  },
  {
    href: '/settings/albums',
    label: 'admin.nav.albums',
    minimum: 'editor',
    group: 'personal',
    ready: true,
  },
  {
    href: '/settings/upload',
    label: 'admin.nav.upload',
    minimum: 'editor',
    group: 'personal',
    ready: true,
  },
  {
    href: '/settings/trash',
    label: 'admin.nav.trash',
    minimum: 'editor',
    group: 'personal',
    ready: true,
  },
  {
    href: '/settings/status',
    label: 'admin.nav.status',
    minimum: 'admin',
    group: 'admin',
    ready: true,
  },
  {
    href: '/settings/users',
    label: 'admin.nav.users',
    minimum: 'admin',
    group: 'admin',
    ready: true,
  },
  {
    href: '/settings/site',
    label: 'admin.nav.site',
    minimum: 'admin',
    group: 'admin',
    ready: true,
  },
  {
    href: '/settings/appearance',
    label: 'admin.nav.appearance',
    minimum: 'admin',
    group: 'admin',
    ready: true,
  },
  {
    href: '/settings/email',
    label: 'admin.nav.email',
    minimum: 'admin',
    group: 'admin',
    ready: true,
  },
  {
    href: '/settings/server',
    label: 'admin.nav.server',
    minimum: 'admin',
    group: 'admin',
    ready: true,
  },
];

/** Screens that other screens link to, once they exist. */
export const READY = {
  upload: NAV.find((item) => item.href === '/settings/upload')?.ready ?? false,
  albumSettings: true,
  publicAlbum: true,
};

export function isRole(value: string | undefined): value is Role {
  return value !== undefined && value in RANK;
}

/** Whether `role` reaches at least `minimum`. */
export function atLeast(role: Role, minimum: Role): boolean {
  return RANK[role] >= RANK[minimum];
}

/** The items a user with `role` sees. */
export function navFor(role: Role): NavItem[] {
  return NAV.filter((item) => item.ready && atLeast(role, item.minimum));
}

/** The item that `pathname` belongs to, for `aria-current`. */
export function currentItem(pathname: string): string | undefined {
  const path = pathname.replace(/\/+$/, '') || '/';
  return [...NAV]
    .sort((a, b) => b.href.length - a.href.length)
    .find((item) => path === item.href || path.startsWith(`${item.href}/`))?.href;
}

/** Where `/settings` leads: albums for those who make them, else the profile. */
export function settingsHome(role: Role): string {
  return atLeast(role, 'editor') ? '/settings/albums' : '/settings/profile';
}

/** Where to go after logging in: a page of this site, never another one. */
export function safeNext(next: string | null): string {
  if (!next || !next.startsWith('/') || next.startsWith('//') || next.includes('\\')) {
    return '/';
  }
  try {
    const url = new URL(next, 'http://local');
    if (url.host !== 'local' || url.pathname === '/login') return '/';
    return url.pathname + url.search;
  } catch {
    return '/';
  }
}
