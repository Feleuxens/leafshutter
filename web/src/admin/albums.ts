// The admin album list: a tree from the flat list, filters, date ranges.
import type { components } from '../api/schema';
import type { Language } from '../i18n';

export type Album = components['schemas']['Album'];
export type Level = components['schemas']['VisibilityLevel'];

export interface AlbumNode {
  album: Album;
  children: AlbumNode[];
}

/** Nests albums under their parents. Albums whose parent isn't in the list
 * (another user's album) are shown at the top level. Keeps the list's order. */
export function buildTree(albums: Album[]): AlbumNode[] {
  const nodes = new Map(albums.map((album) => [album.id, { album, children: [] as AlbumNode[] }]));
  const roots: AlbumNode[] = [];
  for (const node of nodes.values()) {
    const parent = node.album.parent ? nodes.get(node.album.parent) : undefined;
    (parent ? parent.children : roots).push(node);
  }
  return roots;
}

export interface Filter {
  text: string;
  level: Level | 'all';
}

/** The albums matching the filter, as a tree that keeps their ancestors, so
 * a match is shown where it lives. */
export function filterTree(nodes: AlbumNode[], filter: Filter): AlbumNode[] {
  const text = filter.text.trim().toLocaleLowerCase();
  if (!text && filter.level === 'all') return nodes;
  const matches = (album: Album) =>
    (!text || album.title.toLocaleLowerCase().includes(text)) &&
    (filter.level === 'all' || (album.effective ?? album.visibility) === filter.level);
  const walk = (list: AlbumNode[]): AlbumNode[] =>
    list.flatMap((node) => {
      const children = walk(node.children);
      return matches(node.album) || children.length > 0 ? [{ album: node.album, children }] : [];
    });
  return walk(nodes);
}

/** "18 Oct 2026", "18–19 Oct 2026", or the event date; empty without either. */
export function dateRange(album: Album, lang: Language): string {
  const day = (value: string) => new Date(value);
  const first = album.first_capture
    ? day(album.first_capture)
    : album.event_date
      ? day(album.event_date)
      : undefined;
  const last = album.last_capture ? day(album.last_capture) : first;
  if (!first || !last) return '';
  const format = new Intl.DateTimeFormat(lang, {
    day: 'numeric',
    month: 'short',
    year: 'numeric',
    timeZone: 'UTC',
  });
  return first.toDateString() === last.toDateString()
    ? format.format(first)
    : format.formatRange(first, last);
}
