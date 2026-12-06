// The newest albums as an Atom feed (#107), from the API's JSON feed, and
// the query both feeds take.
import type { components } from '../api/schema';

export type AlbumFeed = components['schemas']['AlbumFeed'];

/** The most albums a feed holds; the API's limit. */
export const FEED_MAX = 50;

/**
 * The feed's query from a page URL: `limit` (1 to 50) and `category` (a
 * slug), passed on as they are when valid and left out otherwise.
 */
export function feedQuery(params: URLSearchParams): { limit?: number; category?: string } {
  const query: { limit?: number; category?: string } = {};
  const limit = Number(params.get('limit'));
  if (Number.isInteger(limit) && limit >= 1 && limit <= FEED_MAX) query.limit = limit;
  const category = params.get('category')?.trim();
  if (category && /^[a-z0-9-]{1,80}$/.test(category)) query.category = category;
  return query;
}

const escape = (text: string) => text.replace(/[<>&'"]/g, (c) => `&#${c.charCodeAt(0)};`);

/** An absolute URL: the API gives paths when no public address is set. */
const resolve = (url: string, origin: string) => new URL(url, `${origin}/`).href;

export interface AtomTexts {
  /** "12 photos, 1 video" for an album. */
  counts: (album: AlbumFeed['albums'][number]) => string;
}

/**
 * The Atom document. `self` is the feed's own address; `origin` the site's.
 * Entries link to the album and carry the cover's preview as an enclosure
 * and in their HTML content.
 */
export function atom(feed: AlbumFeed, origin: string, self: string, texts: AtomTexts): string {
  const updated = feed.albums.reduce(
    (latest, a) => (a.updated_at > latest ? a.updated_at : latest),
    feed.albums[0]?.updated_at ?? '1970-01-01T00:00:00Z',
  );
  const entries = feed.albums.map((album) => {
    const url = resolve(album.url, origin);
    const cover = album.cover ? resolve(album.cover.url, origin) : undefined;
    const counts = texts.counts(album);
    const html = [
      cover
        ? `<p><a href="${escape(url)}"><img src="${escape(cover)}" width="${album.cover?.width ?? ''}" height="${album.cover?.height ?? ''}" alt=""></a></p>`
        : '',
      album.description ? `<p>${escape(album.description).replace(/\n/g, '<br>')}</p>` : '',
      counts ? `<p>${escape(counts)}</p>` : '',
    ].join('');
    return [
      '  <entry>',
      `    <id>${escape(url)}</id>`,
      `    <title>${escape(album.title)}</title>`,
      `    <link rel="alternate" type="text/html" href="${escape(url)}"/>`,
      `    <published>${escape(album.date)}T00:00:00Z</published>`,
      `    <updated>${escape(album.updated_at)}</updated>`,
      ...(cover ? [`    <link rel="enclosure" type="image/jpeg" href="${escape(cover)}"/>`] : []),
      ...(album.description ? [`    <summary>${escape(album.description)}</summary>`] : []),
      `    <content type="html">${escape(html)}</content>`,
      '  </entry>',
    ].join('\n');
  });
  return [
    '<?xml version="1.0" encoding="utf-8"?>',
    '<feed xmlns="http://www.w3.org/2005/Atom">',
    `  <id>${escape(self)}</id>`,
    `  <title>${escape(feed.title)}</title>`,
    `  <updated>${escape(updated)}</updated>`,
    `  <link rel="self" type="application/atom+xml" href="${escape(self)}"/>`,
    `  <link rel="alternate" type="text/html" href="${escape(resolve(feed.url, origin))}"/>`,
    `  <author><name>${escape(feed.title)}</name></author>`,
    ...entries,
    '</feed>',
    '',
  ].join('\n');
}
