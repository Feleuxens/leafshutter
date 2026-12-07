// The operator's custom JavaScript (#82), for public pages while it is
// switched on; 404 otherwise. Served by the site itself, so the Content
// Security Policy needs no inline script for it.
import type { APIRoute } from 'astro';

export const GET: APIRoute = ({ locals }) => {
  const code = locals.customCode;
  if (!code?.script_enabled || !code.script.trim()) {
    return new Response('Not found', { status: 404 });
  }
  return new Response(code.script, {
    headers: {
      'content-type': 'text/javascript; charset=utf-8',
      // The address carries a version; a changed script gets a new one.
      'cache-control': 'public, max-age=300',
    },
  });
};
