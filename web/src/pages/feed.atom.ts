// feed.atom: the newest public albums for feed readers (#107), the same as
// the JSON feed at /api/v1/feeds/albums. `?limit=` and `?category=` work
// as there.
import type { APIRoute } from 'astro';
import { LEAFSHUTTER_API_URL, LEAFSHUTTER_PUBLIC_URL } from 'astro:env/server';

import { apiForVisitor } from '../api/client';
import { tCount } from '../i18n';
import { atom, feedQuery } from '../lib/feed';
import { publicOrigin } from '../lib/share';

export const GET: APIRoute = async ({ request, url, locals }) => {
  const api = apiForVisitor(request, undefined, LEAFSHUTTER_API_URL, fetch, locals.requestId);
  const query = feedQuery(url.searchParams);
  const { data } = await api.GET('/api/v1/feeds/albums', { params: { query } });
  if (!data) return new Response('The feed is not available right now.', { status: 503 });
  const origin = publicOrigin(LEAFSHUTTER_PUBLIC_URL, url);
  const search = new URLSearchParams();
  if (query.limit) search.set('limit', String(query.limit));
  if (query.category) search.set('category', query.category);
  const self = `${origin}/feed.atom${search.size ? `?${search}` : ''}`;
  const lang = locals.lang;
  const body = atom(data, origin, self, {
    counts: (album) =>
      [
        album.photo_count > 0 ? tCount(lang, 'count.photos', album.photo_count) : '',
        album.video_count > 0 ? tCount(lang, 'count.videos', album.video_count) : '',
      ]
        .filter(Boolean)
        .join(', '),
  });
  return new Response(body, {
    headers: {
      'content-type': 'application/atom+xml; charset=utf-8',
      'cache-control': 'public, max-age=300',
      'x-robots-tag': 'noindex',
    },
  });
};
