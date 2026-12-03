// Turns the API's image description into <picture> sources. HDR versions
// (with gain maps) are offered only to HDR displays; then AVIF, WebP, and
// JPEG as the fallback every browser reads.
import { thumbHashToDataURL } from 'thumbhash';

import type { components } from '../api/schema';

export type Image = components['schemas']['Image'];
type Source = components['schemas']['ImageSource'];

const FORMATS = ['avif', 'webp', 'jpeg'] as const;
const TYPES: Record<string, string> = {
  avif: 'image/avif',
  webp: 'image/webp',
  jpeg: 'image/jpeg',
};
export const HDR_MEDIA = '(dynamic-range: high)';

export interface PictureSource {
  type: string;
  srcset: string;
  media?: string;
}

export interface Picture {
  sources: PictureSource[];
  src: string;
  srcset: string;
  width: number;
  height: number;
  hdr: boolean;
}

const srcset = (list: Source[]) =>
  [...list]
    .sort((a, b) => a.width - b.width)
    .map((s) => `${s.url} ${s.width}w`)
    .join(', ');

export function picture(image: Image): Picture | undefined {
  const sdr = image.sources.filter((s) => !s.hdr);
  const hdr = image.sources.filter((s) => s.hdr);
  const fallback = sdr.filter((s) => s.format === 'jpeg');
  const base = fallback.length > 0 ? fallback : sdr.length > 0 ? sdr : image.sources;
  if (base.length === 0) return undefined;
  const sources: PictureSource[] = [];
  for (const format of FORMATS) {
    const list = hdr.filter((s) => s.format === format);
    if (list.length > 0)
      sources.push({ type: TYPES[format], srcset: srcset(list), media: HDR_MEDIA });
  }
  // JPEG is the <img> itself; listing it as a source too would be redundant.
  for (const format of FORMATS.slice(0, -1)) {
    const list = sdr.filter((s) => s.format === format);
    if (list.length > 0) sources.push({ type: TYPES[format], srcset: srcset(list) });
  }
  const smallest = [...base].sort((a, b) => a.width - b.width)[0];
  return {
    sources,
    src: smallest.url,
    srcset: srcset(base),
    width: image.width,
    height: image.height,
    hdr: hdr.length > 0,
  };
}

/** The URL of the version closest to `width` pixels, for preloading. */
export function urlFor(image: Image, width: number): string | undefined {
  const sdr = image.sources.filter((s) => !s.hdr && s.format === 'jpeg');
  const list = (sdr.length > 0 ? sdr : image.sources).sort((a, b) => a.width - b.width);
  return (list.find((s) => s.width >= width) ?? list.at(-1))?.url;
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
