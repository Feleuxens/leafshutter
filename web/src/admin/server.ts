// Server-side helpers for admin pages.
import type { AstroGlobal } from 'astro';
import { LEAFSHUTTER_API_URL } from 'astro:env/server';

import { apiForVisitor, type ApiClient } from '../api/client';
import type { Album } from './albums';

/** An API client that acts as the signed-in visitor. */
export function adminApi(astro: AstroGlobal): ApiClient {
  let address: string | undefined;
  try {
    address = astro.clientAddress;
  } catch {
    // Not available when prerendering.
  }
  return apiForVisitor(astro.request, address, LEAFSHUTTER_API_URL, fetch, astro.locals.requestId);
}

/** "Parent / Child / Grandchild" for every album, from the flat list. */
export function albumPaths(albums: Album[]): Map<string, string> {
  const byId = new Map(albums.map((a) => [a.id, a]));
  const paths = new Map<string, string>();
  for (const album of albums) {
    const parts = [album.title];
    let parent = album.parent ? byId.get(album.parent) : undefined;
    while (parent && parts.length < 50) {
      parts.unshift(parent.title);
      parent = parent.parent ? byId.get(parent.parent) : undefined;
    }
    paths.set(album.id, parts.join(' / '));
  }
  return paths;
}
