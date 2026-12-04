// The admin navigation: which items exist, and which a role may see.
import type { MessageKey } from '../i18n';

export type Role = 'owner' | 'admin' | 'editor' | 'viewer';

export interface NavItem {
  href: string;
  label: MessageKey;
  /** The lowest role that may use the item. */
  minimum: Role;
  /** The item's screen exists. Items appear as their features are built. */
  ready: boolean;
}

const RANK: Record<Role, number> = { viewer: 0, editor: 1, admin: 2, owner: 3 };

export const NAV: readonly NavItem[] = [
  { href: '/admin', label: 'admin.nav.overview', minimum: 'viewer', ready: true },
  { href: '/admin/albums', label: 'admin.nav.albums', minimum: 'editor', ready: true },
  { href: '/admin/upload', label: 'admin.nav.upload', minimum: 'editor', ready: true },
  { href: '/admin/users', label: 'admin.nav.users', minimum: 'admin', ready: true },
  { href: '/admin/trash', label: 'admin.nav.trash', minimum: 'editor', ready: true },
  { href: '/admin/settings', label: 'admin.nav.settings', minimum: 'admin', ready: true },
  { href: '/admin/profile', label: 'admin.nav.profile', minimum: 'viewer', ready: true },
];

/** Screens that other screens link to, once they exist. */
export const READY = {
  upload: NAV.find((item) => item.href === '/admin/upload')?.ready ?? false,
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

/** Where to go after signing in: only paths in the admin area. */
export function safeNext(next: string | null): string {
  if (!next || !next.startsWith('/admin') || next.startsWith('//') || next.includes('\\')) {
    return '/admin';
  }
  try {
    const url = new URL(next, 'http://local');
    return url.host === 'local' && url.pathname.startsWith('/admin')
      ? url.pathname + url.search
      : '/admin';
  } catch {
    return '/admin';
  }
}
