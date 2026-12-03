// Turns the API's image description into <picture> sources: AVIF, then
// WebP, then JPEG as the fallback every browser reads.
import { thumbHashToDataURL } from 'thumbhash';

import type { components } from '../api/schema';

export type Image = components['schemas']['Image'];

const ORDER = ['avif', 'webp', 'jpeg'] as const;
const TYPES: Record<string, string> = {
  avif: 'image/avif',
  webp: 'image/webp',
  jpeg: 'image/jpeg',
};

export interface Picture {
  sources: { type: string; srcset: string }[];
  src: string;
  srcset: string;
  width: number;
  height: number;
}

export function picture(image: Image): Picture | undefined {
  const byFormat = (format: string) =>
    image.sources
      .filter((s) => s.format === format)
      .sort((a, b) => a.width - b.width)
      .map((s) => `${s.url} ${s.width}w`)
      .join(', ');
  const fallback = image.sources
    .filter((s) => s.format === 'jpeg')
    .sort((a, b) => a.width - b.width);
  const any = fallback.length > 0 ? fallback : [...image.sources].sort((a, b) => a.width - b.width);
  if (any.length === 0) return undefined;
  const sources = ORDER.slice(0, -1)
    .map((format) => ({ type: TYPES[format], srcset: byFormat(format) }))
    .filter((s) => s.srcset);
  return {
    sources,
    src: any[0].url,
    srcset: any.map((s) => `${s.url} ${s.width}w`).join(', '),
    width: image.width,
    height: image.height,
  };
}

/** A blurred preview as a data URL, or undefined. */
export function placeholderUrl(image: Image | null | undefined): string | undefined {
  if (!image?.placeholder) return undefined;
  try {
    const bytes = Uint8Array.from(atob(image.placeholder), (c) => c.charCodeAt(0));
    return thumbHashToDataURL(bytes);
  } catch {
    return undefined;
  }
}
