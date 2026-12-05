// Reading a master playlist for the quality menu. The server writes one
// variant per rendition, smallest first, each in a folder named after it
// ("720/index.m3u8"), which is also what the menu shows ("720p").

export interface Variant {
  /** "720", from the variant's folder. */
  name: string;
  /** The variant's playlist, absolute. */
  url: string;
  width: number;
  height: number;
}

/** The variants of a master playlist at `base` (its absolute URL). */
export function variants(master: string, base: string): Variant[] {
  const out: Variant[] = [];
  let pending: { width: number; height: number } | undefined;
  for (const raw of master.split('\n')) {
    const line = raw.trim();
    if (line.startsWith('#EXT-X-STREAM-INF:')) {
      const size = /RESOLUTION=(\d+)x(\d+)/.exec(line);
      pending = size
        ? { width: Number(size[1]), height: Number(size[2]) }
        : { width: 0, height: 0 };
    } else if (pending && line && !line.startsWith('#')) {
      out.push({ name: line.split('/')[0], url: new URL(line, base).href, ...pending });
      pending = undefined;
    }
  }
  return out;
}

/** The menu label of a variant: "720p", "1080p", "2160p". */
export function label(variant: Variant): string {
  return /^\d+$/.test(variant.name) ? `${variant.name}p` : variant.name;
}
