// For container health checks: answers without asking the API, so the web
// app counts as healthy while it can serve pages.
import type { APIRoute } from 'astro';

export const GET: APIRoute = () =>
  new Response('ok', { headers: { 'content-type': 'text/plain', 'cache-control': 'no-store' } });
