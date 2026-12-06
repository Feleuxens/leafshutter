// embed.js: shows the newest albums as tiles on another website (#107).
// The admin area shows the snippet that loads it.
import type { APIRoute } from 'astro';

import { embedScript } from '../lib/embed';

const body = embedScript();

export const GET: APIRoute = () =>
  new Response(body, {
    headers: {
      'content-type': 'text/javascript; charset=utf-8',
      'cache-control': 'public, max-age=3600',
      'x-robots-tag': 'noindex',
    },
  });
