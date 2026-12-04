// The API client for server-rendered pages, acting as the visitor (signed in
// or not): the API decides what they may see.
import type { AstroGlobal } from 'astro';
import { LEAFSHUTTER_API_URL } from 'astro:env/server';

import { apiForVisitor, type ApiClient } from '../api/client';

export function visitorApi(astro: AstroGlobal): ApiClient {
  let address: string | undefined;
  try {
    address = astro.clientAddress;
  } catch {
    // Not available when prerendering.
  }
  return apiForVisitor(astro.request, address, LEAFSHUTTER_API_URL, fetch, astro.locals.requestId);
}

/** Pages loaded so far, from `?page=N`, between 1 and 50. */
export function pagesFrom(url: URL): number {
  const n = Number.parseInt(url.searchParams.get('page') ?? '1', 10);
  return Math.min(Math.max(Number.isFinite(n) ? n : 1, 1), 50);
}
