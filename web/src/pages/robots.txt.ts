// robots.txt: AI crawlers are asked to stay away (unless an admin turns
// that off), and search engines find the sitemap. Which pages they may index
// is said by each page's robots tag; crawlers are recognized by their
// address, never by this file (#95).
import type { APIRoute } from 'astro';
import { LEAFSHUTTER_PUBLIC_URL } from 'astro:env/server';

import { robots } from '../lib/robots';
import { publicOrigin } from '../lib/share';

export const GET: APIRoute = ({ locals, url }) =>
  new Response(robots(publicOrigin(LEAFSHUTTER_PUBLIC_URL, url), locals.site.blockAiCrawlers), {
    headers: {
      'content-type': 'text/plain; charset=utf-8',
      'cache-control': 'public, max-age=3600',
    },
  });
