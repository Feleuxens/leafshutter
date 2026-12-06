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
}

export function report(api: ApiClient, event: CountEvent, target: CountTarget): void {
  void api
    .POST('/api/v1/albums/{id}/events', {
      params: { path: { id: target.album }, query: { secret: target.secret } },
      body: { event, item: target.item },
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
