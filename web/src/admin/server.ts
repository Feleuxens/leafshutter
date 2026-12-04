// Server-side helpers for admin pages.
import type { Album } from './albums';

/** The API client for admin pages: acts as the signed-in visitor. */
export { visitorApi as adminApi } from '../lib/visitor';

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
