// Reading a master playlist for the quality menu. The server writes one
// variant per rendition, each in a folder named after it ("720/index.m3u8"),
// which is also what the menu shows ("720p"). HDR renditions (#51) sit in
// folders like "1080-hdr", marked by VIDEO-RANGE, and appear in the menu
// instead of their SDR twin where the display shows HDR ("1080p HDR").

export type VideoRange = 'SDR' | 'HLG' | 'PQ';

export interface Variant {
  /** "720", or "1080-hdr", from the variant's folder. */
  name: string;
  /** The variant's playlist, absolute. */
  url: string;
  width: number;
  height: number;
  range: VideoRange;
}

/** The variants of a master playlist at `base` (its absolute URL). */
export function variants(master: string, base: string): Variant[] {
  const out: Variant[] = [];
  let pending: Omit<Variant, 'name' | 'url'> | undefined;
  for (const raw of master.split('\n')) {
    const line = raw.trim();
    if (line.startsWith('#EXT-X-STREAM-INF:')) {
      const size = /RESOLUTION=(\d+)x(\d+)/.exec(line);
      const range = /VIDEO-RANGE=(SDR|HLG|PQ)/.exec(line)?.[1] as VideoRange | undefined;
      pending = {
        width: size ? Number(size[1]) : 0,
        height: size ? Number(size[2]) : 0,
        range: range ?? 'SDR',
      };
    } else if (pending && line && !line.startsWith('#')) {
      out.push({ name: line.split('/')[0], url: new URL(line, base).href, ...pending });
      pending = undefined;
    }
  }
  return out;
}

/** The size a variant stands for: "1080" for "1080-hdr". */
function size(variant: Variant): string {
  return variant.name.replace(/-hdr$/, '');
}

/** The menu label of a variant: "720p", "2160p", "1080p HDR". */
export function label(variant: Variant): string {
  const name = size(variant);
  const base = /^\d+$/.test(name) ? `${name}p` : name;
  return variant.range === 'SDR' ? base : `${base} HDR`;
}

/**
 * The variants the quality menu offers, smallest first: one per size, the
 * HDR one where `hdr` (the display shows HDR and the browser plays it) and
 * one exists, otherwise the SDR one.
 */
export function menuVariants(list: Variant[], hdr: boolean): Variant[] {
  const sdr = list.filter((v) => v.range === 'SDR');
  const twin = (v: Variant) =>
    hdr ? list.find((h) => h.range !== 'SDR' && size(h) === size(v)) : undefined;
  return sdr.map((v) => twin(v) ?? v).sort((a, b) => a.width * a.height - b.width * b.height);
}

/** A codec string the HDR renditions use, to ask whether the browser plays them. */
export const HDR_CODECS = 'video/mp4; codecs="hvc1.2.4.L123.B0"';

/** Whether this display shows HDR, as far as the browser tells. */
export function hdrDisplay(): boolean {
  return typeof matchMedia === 'function' && matchMedia('(dynamic-range: high)').matches;
}
