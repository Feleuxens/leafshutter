// Icons for links in the header, the footer and on profiles: four general
// icons in the site's line style, and platform logos from Simple Icons (CC0),
// unchanged and in one colour, as the platforms' brand guidelines ask. The
// server accepts exactly the names in `LinkIcon`; this table must cover each.
import {
  si500px,
  siBehance,
  siBluesky,
  siFacebook,
  siFlickr,
  siGithub,
  siGlass,
  siInstagram,
  siKofi,
  siMastodon,
  siPatreon,
  siPinterest,
  siPixelfed,
  siThreads,
  siTiktok,
  siTumblr,
  siUnsplash,
  siVimeo,
  siVsco,
  siX,
  siYoutube,
} from 'simple-icons';

import type { components } from '../api/schema';
import type { IconName } from '../components/ui/icons';
import type { MessageKey } from '../i18n';

export type LinkIconName = components['schemas']['LinkIcon'];

export type LinkIconDrawing =
  /** One of the site's line icons, with a translated name. */
  | { kind: 'line'; icon: IconName; name: MessageKey }
  /** A platform logo: one filled path on a 24 × 24 grid. */
  | { kind: 'brand'; path: string; name: string };

const brand = (icon: { path: string; title: string }): LinkIconDrawing => ({
  kind: 'brand',
  path: icon.path,
  name: icon.title,
});

export const LINK_ICONS: Record<LinkIconName, LinkIconDrawing> = {
  website: { kind: 'line', icon: 'globe', name: 'linkIcon.website' },
  email: { kind: 'line', icon: 'mail', name: 'linkIcon.email' },
  shop: { kind: 'line', icon: 'bag', name: 'linkIcon.shop' },
  feed: { kind: 'line', icon: 'feed', name: 'linkIcon.feed' },
  '500px': brand(si500px),
  behance: brand(siBehance),
  bluesky: brand(siBluesky),
  facebook: brand(siFacebook),
  flickr: brand(siFlickr),
  github: brand(siGithub),
  glass: brand(siGlass),
  instagram: brand(siInstagram),
  kofi: brand(siKofi),
  mastodon: brand(siMastodon),
  patreon: brand(siPatreon),
  pinterest: brand(siPinterest),
  pixelfed: brand(siPixelfed),
  threads: brand(siThreads),
  tiktok: brand(siTiktok),
  tumblr: brand(siTumblr),
  unsplash: brand(siUnsplash),
  vimeo: brand(siVimeo),
  vsco: brand(siVsco),
  x: brand(siX),
  youtube: brand(siYoutube),
};

/** The general icons first, then the platforms by name: for choosing one. */
export const LINK_ICON_ORDER = (Object.keys(LINK_ICONS) as LinkIconName[]).sort((a, b) => {
  const [da, db] = [LINK_ICONS[a], LINK_ICONS[b]];
  if (da.kind !== db.kind) return da.kind === 'line' ? -1 : 1;
  return da.kind === 'line' ? 0 : da.name.localeCompare(db.name, 'en', { sensitivity: 'base' });
});

// Hosts of platforms, matched with their subdomains. Fediverse servers such
// as Mastodon and Pixelfed run under many names; only the obvious ones are
// recognised, the others are picked by hand.
const HOSTS: [RegExp, LinkIconName][] = [
  [/(^|\.)instagram\.com$/, 'instagram'],
  [/(^|\.)bsky\.app$/, 'bluesky'],
  [/(^|\.)threads\.(net|com)$/, 'threads'],
  [/(^|\.)(flickr\.com|flic\.kr)$/, 'flickr'],
  [/(^|\.)500px\.com$/, '500px'],
  [/(^|\.)glass\.photo$/, 'glass'],
  [/(^|\.)unsplash\.com$/, 'unsplash'],
  [/(^|\.)vsco\.co$/, 'vsco'],
  [/(^|\.)behance\.net$/, 'behance'],
  [/(^|\.)(youtube\.com|youtu\.be)$/, 'youtube'],
  [/(^|\.)vimeo\.com$/, 'vimeo'],
  [/(^|\.)tiktok\.com$/, 'tiktok'],
  [/(^|\.)(facebook\.com|fb\.com)$/, 'facebook'],
  [/(^|\.)(x\.com|twitter\.com)$/, 'x'],
  [/(^|\.)pinterest\.[a-z.]+$/, 'pinterest'],
  [/(^|\.)tumblr\.com$/, 'tumblr'],
  [/(^|\.)github\.com$/, 'github'],
  [/(^|\.)patreon\.com$/, 'patreon'],
  [/(^|\.)ko-fi\.com$/, 'kofi'],
  [/(^|\.)pixelfed\.[a-z.]+$/, 'pixelfed'],
  [/mastodon|(^|\.)mstdn\./, 'mastodon'],
];

/** The icon an address suggests, or undefined when it suggests none. */
export function guessLinkIcon(url: string): LinkIconName | undefined {
  const value = url.trim();
  if (/^mailto:/i.test(value)) return 'email';
  const match = /^https?:\/\/([^/?#:]+)([^?#]*)/i.exec(value);
  if (!match) return undefined;
  const host = match[1].toLowerCase();
  const found = HOSTS.find(([pattern]) => pattern.test(host));
  if (found) return found[1];
  if (/(\.atom|\.rss|\/feed|\/rss)\/?$/i.test(match[2])) return 'feed';
  return undefined;
}

/**
 * A link's icon after its address changed from `before` to `after`: the
 * icon the new address suggests, while the icon is unset or still the one
 * the old address suggested; otherwise the icon someone picked.
 */
export function followIcon(
  icon: LinkIconName | null | undefined,
  before: string,
  after: string,
): LinkIconName | undefined {
  if (!icon || icon === guessLinkIcon(before)) return guessLinkIcon(after);
  return icon;
}

/** What a link shows without a label: its address without the scheme. */
export function addressText(url: string): string {
  return url
    .trim()
    .replace(/^mailto:/i, '')
    .replace(/^https?:\/\//i, '')
    .replace(/\/$/, '');
}
