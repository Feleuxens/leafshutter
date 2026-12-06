// What the admin area offers to copy for showing albums on other websites
// (#107): the embed snippet and the feed addresses, and the list of
// websites as the setting `feeds.allowed_origins` stores it.

export interface FeedChoice {
  limit: number;
  category?: string;
}

function query({ limit, category }: FeedChoice): string {
  const search = new URLSearchParams({ limit: String(limit) });
  if (category) search.set('category', category);
  return search.toString();
}

const attribute = (text: string) => text.replace(/&/g, '&amp;').replace(/"/g, '&quot;');

export function feedUrls(origin: string, choice: FeedChoice): { atom: string; json: string } {
  const q = query(choice);
  return {
    atom: `${origin}/feed.atom?${q}`,
    json: `${origin}/api/v1/feeds/albums?${q}`,
  };
}

/** The HTML to paste into another website. */
export function embedSnippet(origin: string, { limit, category }: FeedChoice): string {
  const attributes = [`data-leafshutter-albums`, `data-limit="${limit}"`];
  if (category) attributes.push(`data-category="${attribute(category)}"`);
  return `<div ${attributes.join(' ')}></div>\n<script src="${attribute(origin)}/embed.js" async></script>`;
}

// The rule of `settings::is_origin` on the server.
const ORIGIN =
  /^https?:\/\/(\[[0-9a-f:.]+\]|[a-z0-9]([a-z0-9.-]{0,251}[a-z0-9])?)(:[1-9][0-9]{0,4})?$/;

/**
 * The websites typed into the setting, one per line: trimmed, lower-case,
 * without a trailing slash or path, duplicates and empty lines removed. A
 * line that isn't a website address is returned as `invalid`.
 */
export function parseOrigins(text: string): { list: string[] } | { invalid: string } {
  const list: string[] = [];
  for (const line of text.split(/[\n,]/)) {
    const raw = line.trim();
    if (!raw) continue;
    let origin = raw.toLowerCase();
    try {
      const url = new URL(origin);
      // A copied page address keeps only its origin.
      if (url.protocol === 'https:' || url.protocol === 'http:') origin = url.origin;
    } catch {
      return { invalid: raw };
    }
    if (!ORIGIN.test(origin)) return { invalid: raw };
    if (!list.includes(origin)) list.push(origin);
  }
  return { list };
}
