// Lists of photos across albums: search results, a category's and a tag's
// photos. A photo opened from one steps through that list, not through its
// album, and closes back to it (#116). The list and the photo's place in it
// travel in the photo page's query string (`?search=…&i=3`,
// `?category=slug&i=3`, `?tag=slug&i=3`), so this works without
// JavaScript. The photo page checks the place against the list itself.
import type { ApiClient } from '../api/client';
import type { components } from '../api/schema';

export type PhotoList =
  | { kind: 'search'; q: string }
  | { kind: 'category'; slug: string }
  | { kind: 'tag'; slug: string };

export type ListItem = components['schemas']['CategoryItem'] | components['schemas']['ListedPhoto'];

/** A photo's place in a list, counted from 0. */
export interface ListPlace {
  list: PhotoList;
  index: number;
}

/** The longest search kept, as on the search page. */
const MAX_QUERY = 200;
/** The longest category or tag slug looked at. */
const MAX_SLUG = 200;
/** Places further down are ignored: no list is loaded that far. */
const MAX_INDEX = 1_000_000;

/** The query string of a photo page opened at `index` in `list`. */
export function placeQuery(list: PhotoList, index: number): string {
  const params = new URLSearchParams();
  if (list.kind === 'search') params.set('search', list.q);
  else params.set(list.kind, list.slug);
  params.set('i', String(index));
  return `?${params}`;
}

/** The place a photo page was opened at, from its query string. */
export function parsePlace(params: URLSearchParams): ListPlace | undefined {
  const i = params.get('i') ?? '';
  if (!/^\d{1,7}$/.test(i)) return undefined;
  const index = Number.parseInt(i, 10);
  if (index > MAX_INDEX) return undefined;
  const q = params.get('search');
  const category = params.get('category');
  const tag = params.get('tag');
  if ([q, category, tag].filter((v) => v !== null).length !== 1) return undefined;
  let list: PhotoList | undefined;
  if (q !== null) list = q.trim() ? { kind: 'search', q: q.slice(0, MAX_QUERY) } : undefined;
  else {
    const slug = (category ?? tag ?? '').slice(0, MAX_SLUG);
    if (slug) list = category !== null ? { kind: 'category', slug } : { kind: 'tag', slug };
  }
  return list && { list, index };
}

/** The page that shows the list. */
export function listPage(list: PhotoList): string {
  if (list.kind === 'search') return `/search?${new URLSearchParams({ q: list.q })}`;
  const prefix = list.kind === 'category' ? '/c/' : '/t/';
  return `${prefix}${encodeURIComponent(list.slug)}`;
}

/** Photos of a list from `offset`, and how many the list holds. */
export async function loadList(
  api: ApiClient,
  list: PhotoList,
  offset: number,
  limit: number,
): Promise<{ items: ListItem[]; total: number } | undefined> {
  const query = { offset, limit };
  const fromHeader = (response: Response) =>
    Number.parseInt(response.headers.get('x-total-count') ?? '0', 10);
  try {
    if (list.kind === 'search') {
      const { data } = await api.GET('/api/v1/search', {
        params: { query: { q: list.q, ...query } },
      });
      return data && { items: data.photos, total: data.photo_total };
    }
    const { data, response } =
      list.kind === 'category'
        ? await api.GET('/api/v1/categories/{slug}/media', {
            params: { path: { slug: list.slug }, query },
          })
        : await api.GET('/api/v1/tags/{slug}/media', {
            params: { path: { slug: list.slug }, query },
          });
    return data && { items: data, total: fromHeader(response) };
  } catch {
    return undefined;
  }
}

/** A photo's neighbours and position in a list. */
export interface Neighbours {
  previous?: ListItem;
  next?: ListItem;
  /** Counted from 0. */
  index: number;
  total: number;
}

/** How far a photo may have moved since its link was made: one place, when
 * a photo before it was moved to the trash or a new one came in. */
const DRIFT = 1;

/** Where to load from to find a photo opened at `index`: enough around it
 * to find it one place off, with both its neighbours. */
export function windowAround(index: number): { offset: number; limit: number } {
  const offset = Math.max(0, index - DRIFT - 1);
  return { offset, limit: index + DRIFT + 2 - offset };
}

/** Finds the photo (`id` in the album `album`) in a window of the list
 * loaded from `offset`, at most one place off `index`. */
export function neighboursIn(
  items: ListItem[],
  offset: number,
  total: number,
  index: number,
  album: string,
  id: string,
): Neighbours | undefined {
  const at = items.findIndex(
    (item, j) => item.id === id && item.album === album && Math.abs(offset + j - index) <= DRIFT,
  );
  if (at === -1) return undefined;
  return {
    previous: items[at - 1],
    next: items[at + 1],
    index: offset + at,
    total,
  };
}
