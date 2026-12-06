// sitemap.xml: the overview and the albums search engines may index, and
// nothing else (#95). The API decides which those are.
import type { APIRoute } from 'astro';
import { LEAFSHUTTER_API_URL, LEAFSHUTTER_PUBLIC_URL } from 'astro:env/server';

import { apiForVisitor } from '../api/client';
import { sitemap } from '../lib/robots';
import { publicOrigin } from '../lib/share';

export const GET: APIRoute = async ({ request, url, locals }) => {
  const api = apiForVisitor(request, undefined, LEAFSHUTTER_API_URL, fetch, locals.requestId);
  const { data } = await api.GET('/api/v1/sitemap');
  const body = sitemap(
    publicOrigin(LEAFSHUTTER_PUBLIC_URL, url),
    data?.overview ?? false,
    data?.albums ?? [],
  );
  return new Response(body, {
    headers: {
      'content-type': 'application/xml; charset=utf-8',
      'cache-control': 'public, max-age=3600',
      'x-robots-tag': 'noindex',
    },
  });
};
