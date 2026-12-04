// Link previews (OpenGraph, Twitter Cards) and canonical URLs.
import type { Image } from './images';

export interface ShareMeta {
  title: string;
  description: string;
  /** Path on this site, for og:url. */
  path: string;
  image?: Image['preview'];
}

/** The site's public origin: the configured address, otherwise the request's. */
export function publicOrigin(configured: string | undefined, request: URL): string {
  return (configured ?? request.origin).replace(/\/+$/, '');
}

/** Absolute URL for a path on this site. */
export function absolute(origin: string, path: string): string {
  return `${origin}${path.startsWith('/') ? path : `/${path}`}`;
}

/** Text for a description tag: one line, at most about 200 characters. */
export function summary(text: string, max = 200): string {
  const line = text.replace(/\s+/g, ' ').trim();
  return line.length <= max ? line : `${line.slice(0, max - 1).trimEnd()}…`;
}
