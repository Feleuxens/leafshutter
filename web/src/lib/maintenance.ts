// Maintenance mode (#106) for pages: who sees the site, who the maintenance
// page. The API answers visitors' requests with 503 itself; this decides for
// the pages the web app renders.
import { atLeast, type Role } from '../admin/nav';

export const MAINTENANCE_PATH = '/maintenance';
/** Matches maintenance::RETRY_AFTER_SECONDS in the server. */
export const RETRY_AFTER_SECONDS = 3600;

/** Pages everyone may open during maintenance: the maintenance page itself
 * (the middleware's rewrite runs it again), signing in, invitations and
 * password resets. The settings area needs a signed-in user anyway. */
function openToEveryone(path: string): boolean {
  return (
    path === MAINTENANCE_PATH ||
    path === '/login' ||
    path === '/forgot-password' ||
    path === '/settings' ||
    ['/settings/', '/reset-password/', '/invite/'].some((prefix) => path.startsWith(prefix))
  );
}

/**
 * What a page request gets while maintenance mode is `on`: the site as usual
 * (`site`), the site with a banner saying maintenance mode is on (`banner`,
 * for admins and editors), or the maintenance page (`page`).
 */
export function maintenanceFor(
  on: boolean,
  role: Role | undefined,
  path: string,
): 'site' | 'banner' | 'page' {
  if (!on) return 'site';
  if (role !== undefined && atLeast(role, 'editor')) return 'banner';
  return openToEveryone(path) ? 'site' : 'page';
}
