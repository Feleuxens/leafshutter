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
  /** Shown only to users who handle removal requests (`handles_removals`). */
  removals?: boolean;
  /** For admin items: the folding group under "Administration". */
  section?: AdminSection;
}

/** The groups that fold the admin sections, in the order they are shown. */
export const ADMIN_SECTIONS = ['website', 'content', 'system'] as const;
export type AdminSection = (typeof ADMIN_SECTIONS)[number];

const RANK: Record<Role, number> = { viewer: 0, editor: 1, admin: 2, owner: 3 };

export const NAV: readonly NavItem[] = [
  {
    href: '/settings/profile',
    label: 'admin.nav.profile',
    minimum: 'viewer',
    group: 'personal',
  },
  {
    href: '/settings/albums',
    label: 'admin.nav.albums',
    minimum: 'editor',
    group: 'personal',
  },
  {
    href: '/settings/without-album',
    label: 'admin.nav.unfiled',
    minimum: 'editor',
    group: 'personal',
  },
  {
    href: '/settings/shared',
    label: 'admin.nav.shared',
    minimum: 'viewer',
    group: 'personal',
  },
  {
    href: '/settings/upload',
    label: 'admin.nav.upload',
    minimum: 'editor',
    group: 'personal',
  },
  {
    href: '/settings/trash',
    label: 'admin.nav.trash',
    minimum: 'editor',
    group: 'personal',
  },
  {
    href: '/settings/removal-requests',
    label: 'admin.nav.removals',
    minimum: 'editor',
    group: 'personal',
    removals: true,
  },
  {
    href: '/settings/site',
    label: 'admin.nav.site',
    minimum: 'admin',
    group: 'admin',
    section: 'website',
  },
  {
    href: '/settings/appearance',
    label: 'admin.nav.appearance',
    minimum: 'admin',
    group: 'admin',
    section: 'website',
  },
  {
    href: '/settings/pages',
    label: 'admin.nav.pages',
    minimum: 'admin',
    group: 'admin',
    section: 'website',
  },
  {
    href: '/settings/code',
    label: 'admin.nav.code',
    minimum: 'admin',
    group: 'admin',
    section: 'website',
  },
  {
    href: '/settings/privacy',
    label: 'admin.nav.privacy',
    minimum: 'admin',
    group: 'admin',
    section: 'website',
  },
  {
    href: '/settings/categories',
    label: 'admin.nav.categories',
    minimum: 'admin',
    group: 'admin',
    section: 'content',
  },
  {
    href: '/settings/tags',
    label: 'admin.nav.tags',
    minimum: 'admin',
    group: 'admin',
    section: 'content',
  },
  {
    href: '/settings/import',
    label: 'admin.nav.import',
    minimum: 'admin',
    group: 'admin',
    section: 'content',
  },
  {
    href: '/settings/redirects',
    label: 'admin.nav.redirects',
    minimum: 'admin',
    group: 'admin',
    section: 'content',
  },
  {
    href: '/settings/status',
    label: 'admin.nav.status',
    minimum: 'admin',
    group: 'admin',
    section: 'system',
  },
  {
    href: '/settings/users',
    label: 'admin.nav.users',
    minimum: 'admin',
    group: 'admin',
    section: 'system',
  },
  {
    href: '/settings/email',
    label: 'admin.nav.email',
    minimum: 'admin',
    group: 'admin',
    section: 'system',
  },
  {
    href: '/settings/server',
    label: 'admin.nav.server',
    minimum: 'admin',
    group: 'admin',
    section: 'system',
  },
];

export function isRole(value: string | undefined): value is Role {
  return value !== undefined && value in RANK;
}

/** A signed-in user's role; unknown values count as the lowest. */
export function roleOf(user: { role: string }): Role {
  return isRole(user.role) ? user.role : 'viewer';
}

/** Whether `role` reaches at least `minimum`. */
export function atLeast(role: Role, minimum: Role): boolean {
  return RANK[role] >= RANK[minimum];
}

/** The items a user with `role` sees; `removals`: they handle removal
 * requests (admins, and album owners when the site lets them). */
export function navFor(role: Role, removals = false): NavItem[] {
  return NAV.filter((item) => atLeast(role, item.minimum) && (!item.removals || removals));
}

/** The admin items in their folding groups, leaving out empty groups. */
export function adminSections(items: NavItem[]): { section: AdminSection; items: NavItem[] }[] {
  return ADMIN_SECTIONS.map((section) => ({
    section,
    items: items.filter((item) => item.group === 'admin' && item.section === section),
  })).filter((group) => group.items.length > 0);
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
