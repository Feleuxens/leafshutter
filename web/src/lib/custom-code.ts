// HTML snippets and custom JavaScript (#82): which pages load them, and the
// Content Security Policy those pages get. Everything else keeps the strict
// policy: the admin area and the pages where people type passwords or
// personal details never run code or load files from other servers.
import type { components } from '../api/schema';

export type CustomCode = components['schemas']['CustomCode'];
type Sources = components['schemas']['CspSources'];

/** Paths that never load custom code: the admin area, signing in and
 * everything around accounts, setup, and pages for checks and errors that
 * aren't the site's own content. */
const NEVER = [
  '/settings',
  '/login',
  '/invite',
  '/reset-password',
  '/forgot-password',
  '/setup',
  '/maintenance',
  '/styleguide',
  '/styleguide-error',
];

/** Whether a page at `path` may load custom code. Pages that ask for an
 * album's password or a removal request opt out themselves, because they
 * are shown at album and photo addresses. */
export function loadsCustomCode(path: string): boolean {
  return !NEVER.some((prefix) => path === prefix || path.startsWith(`${prefix}/`));
}

/** The strict policy: everything from this site only. Inline scripts and
 * styles are needed for islands and themes. */
const BASE: [string, string[]][] = [
  ['default-src', ["'self'"]],
  ['script-src', ["'self'", "'unsafe-inline'"]],
  ['style-src', ["'self'", "'unsafe-inline'"]],
  ['img-src', ["'self'", 'data:', 'blob:']],
  ['font-src', ["'self'"]],
  ['connect-src', ["'self'"]],
  ['media-src', ["'self'", 'blob:']],
  ['frame-src', ["'self'"]],
  ['object-src', ["'none'"]],
  ['base-uri', ["'self'"]],
  ['form-action', ["'self'"]],
  // The admin area shows the site in a frame for the live preview.
  ['frame-ancestors', ["'self'"]],
];

const DIRECTIVE: Record<keyof Sources, string> = {
  scripts: 'script-src',
  styles: 'style-src',
  images: 'img-src',
  fonts: 'font-src',
  connections: 'connect-src',
  frames: 'frame-src',
  media: 'media-src',
};

/** Only what the server accepts: HTTPS origins, with an optional `*.`. */
const ORIGIN = /^https:\/\/(\*\.)?[a-z0-9-]+(\.[a-z0-9-]+)+(:\d{1,5})?$/;

/** The upload page compiles WebAssembly to hash files before sending them
 * (hash-wasm). Only this page may; JavaScript `eval` stays blocked. */
const WASM_PAGES = ['/settings/upload'];

/** Whether the page at `path` may compile WebAssembly. */
export function allowsWasm(path: string): boolean {
  const trimmed = path.length > 1 ? path.replace(/\/$/, '') : path;
  return WASM_PAGES.includes(trimmed);
}

/** The policy for a page; `sources` widen it for public pages, `wasm`
 * allows compiling WebAssembly. */
export function contentSecurityPolicy(sources?: Sources, { wasm = false } = {}): string {
  return BASE.map(([name, values]) => {
    const own = wasm && name === 'script-src' ? [...values, "'wasm-unsafe-eval'"] : values;
    const extra = sources
      ? (Object.keys(DIRECTIVE) as (keyof Sources)[])
          .filter((kind) => DIRECTIVE[kind] === name)
          .flatMap((kind) => sources[kind] ?? [])
          .filter((origin) => ORIGIN.test(origin))
      : [];
    return [name, ...own, ...new Set(extra)].join(' ');
  }).join('; ');
}

/** Every origin the allowlist names, for the privacy settings' note. */
export function externalOrigins(sources: Sources | undefined): string[] {
  if (!sources) return [];
  return [...new Set(Object.values(sources).flat())].sort();
}

/** A short version for the address of the script or the stylesheet, so
 * browsers fetch a changed one at once. Not a security measure. */
export function scriptVersion(script: string): string {
  let hash = 0;
  for (let i = 0; i < script.length; i++) hash = (hash * 31 + script.charCodeAt(i)) | 0;
  return (hash >>> 0).toString(36);
}
