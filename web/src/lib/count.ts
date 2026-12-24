// Counters (#101): tells the server that a visitor viewed an album or photo,
// or used the share button. The server decides whether it counts (no
// programs, no repeats within 30 minutes, not the album's owner) and keeps
// nothing that identifies the visitor. Never awaited by a page: counting
// must not slow anything down, and a failure changes nothing for the visitor.
import type { ApiClient } from '../api/client';
import { t, type Language } from '../i18n/public';

export type CountEvent = 'view' | 'share';

export interface CountTarget {
  album: string;
  secret?: string;
  /** A photo or video in the album; without it, the album itself. */
  item?: string;
  /** For views: the page that led here, from [`outsideReferrer`]. */
  referrer?: string;
}

/**
 * The address of the page that led a visitor here, unless it is on this site
 * (`hosts`: its names in the request). The server keeps it only while the
 * site counts where visitors come from, and never what follows `?` or `#`,
 * which is left out here already.
 */
export function outsideReferrer(
  referrer: string | null | undefined,
  hosts: (string | null | undefined)[],
): string | undefined {
  if (!referrer) return undefined;
  try {
    const url = new URL(referrer);
    if (hosts.some((host) => host?.toLowerCase() === url.host)) return undefined;
    url.search = '';
    url.hash = '';
    return url.href;
  } catch {
    return undefined;
  }
}

/** [`outsideReferrer`] of a page request, on the server. */
export function requestReferrer(request: Request): string | undefined {
  const forwarded = request.headers.get('x-forwarded-host')?.split(',') ?? [];
  return outsideReferrer(request.headers.get('referer'), [
    request.headers.get('host'),
    new URL(request.url).host,
    ...forwarded.map((host) => host.trim()),
  ]);
}

export type SitePage = 'home' | 'category' | 'tag' | 'profile' | 'search' | 'custom';

/** Tells the server that a visitor opened a page that isn't an album or
 * photo. `key` (a slug or username) tells pages of one kind apart. */
export function reportPage(api: ApiClient, request: Request, page: SitePage, key?: string): void {
  void api
    .POST('/api/v1/events', { body: { page, key, referrer: requestReferrer(request) } })
    .catch(() => undefined);
}

export function report(api: ApiClient, event: CountEvent, target: CountTarget): void {
  void api
    .POST('/api/v1/albums/{id}/events', {
      params: { path: { id: target.album }, query: { secret: target.secret } },
      body: { event, item: target.item, referrer: target.referrer },
    })
    .catch(() => undefined);
}

export interface VisibleCounts {
  views?: number | null;
  downloads?: number | null;
  shares?: number | null;
}

/**
 * The counts a visitor may see, as texts such as "1.2K views". Numbers are
 * rounded: visitors don't need them exact.
 */
export function countTexts(counts: VisibleCounts | null | undefined, lang: Language): string[] {
  if (!counts) return [];
  const compact = new Intl.NumberFormat(lang, { notation: 'compact', maximumFractionDigits: 1 });
  const plural = new Intl.PluralRules(lang);
  const texts: string[] = [];
  for (const kind of ['views', 'downloads', 'shares'] as const) {
    const n = counts[kind];
    if (n == null) continue;
    const form = plural.select(n) === 'one' ? 'one' : 'other';
    texts.push(t(lang, `count.${kind}.${form}`, { count: compact.format(n) }));
  }
  return texts;
}
