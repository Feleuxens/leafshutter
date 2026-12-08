// The operator's custom CSS (#81), for public pages; 404 without any.
// Served by the site itself, so the Content Security Policy needs nothing
// new for it. The admin area never links it, so a broken stylesheet can't
// lock the operator out.
import type { APIRoute } from 'astro';

export const GET: APIRoute = ({ locals }) => {
  const css = locals.customCode?.css;
  if (!css?.trim()) {
    return new Response('Not found', { status: 404 });
  }
  return new Response(css, {
    headers: {
      'content-type': 'text/css; charset=utf-8',
      // The address carries a version; changed CSS gets a new one.
      'cache-control': 'public, max-age=300',
    },
  });
};
