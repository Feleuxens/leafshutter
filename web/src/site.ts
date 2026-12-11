// The site's identity, texts and links, from GET /api/v1/site (the branding
// settings), shaped for one visitor's language. Changes show on the next
// page view.
import type { components } from './api/schema';
import { isLanguage, t, type Language } from './i18n';
import type { LinkIconName } from './lib/link-icons';
import { themeCss } from './lib/theme';

export type SiteInfo = components['schemas']['SiteInfo'];
type ApiLink = components['schemas']['SiteLink'];

export interface SiteLink {
  label: string;
  href: string;
  /** Points to another site: opens in a new tab. */
  external: boolean;
  /** Shown before the label. */
  icon?: LinkIconName;
  /** Shows only the icon; the label becomes its accessible name. */
  iconOnly?: boolean;
}

export interface Site {
  name: string;
  /** The site's default language, for texts missing in the visitor's. */
  language: Language;
  subtitle: string;
  logo?: { url: string; width?: number | null; height?: number | null };
  /** Icon URLs by size; empty for the bundled icon. */
  icons: Record<string, string>;
  navLinks: SiteLink[];
  footerLinks: SiteLink[];
  /** The legal notice and privacy policy, when set; also at the end of
   * `footerLinks`. */
  legalLinks: SiteLink[];
  copyright: string;
  intro: { label: string; heading: string; text: string };
  privacyUrl?: string;
  /** The legal notice, which tells visitors how to reach the site's owner. */
  legalNoticeUrl?: string;
  /** Palette, fonts and grid gap as CSS; empty for the defaults. */
  themeCss: string;
  layout: SiteInfo['layout'];
  /** Forced colour mode, or undefined to follow the visitor's system. */
  colorMode?: 'light' | 'dark';
  /** Search engines may index the overview. */
  indexable: boolean;
  /** robots.txt asks AI crawlers to stay away. */
  blockAiCrawlers: boolean;
  /** The start page may list albums by how often they were viewed. */
  mostViewed: boolean;
  /** Maintenance mode is on: visitors see the maintenance page (#106). */
  maintenance: boolean;
  /** The maintenance page's message in the visitor's language; empty for
   * the standard text. */
  maintenanceMessage: string;
}

/** What a fresh instance shows, and what pages use if the API is down. */
export const DEFAULT_SITE: SiteInfo = {
  name: 'Leafshutter',
  subtitle: '',
  language: 'en',
  logo: null,
  icons: {},
  copyright_notice: '',
  copyright_url: '',
  intro: {},
  header_links: [],
  footer_links: [],
  legal_notice_url: '',
  privacy_url: '',
  theme: {
    palette: 'darkroom',
    custom_palette: { light: {}, dark: {} },
    fonts: { heading: 'inter', text: 'inter' },
    uploaded_fonts: [],
  },
  layout: {
    banner: 'newest',
    banner_album: null,
    tile_titles: 'over',
    grid_gap: 'tight',
    photo_layout: 'rows',
    pagination: 'endless',
    category_filter: true,
    profile_menu: true,
    color_mode: 'system',
  },
  indexable: false,
  block_ai_crawlers: true,
  most_viewed: false,
  maintenance: false,
  maintenance_message: {},
  custom_code: {
    head: '',
    body_start: '',
    footer: '',
    script_enabled: false,
    script: '',
    css: '',
    sources: {
      scripts: [],
      styles: [],
      images: [],
      fonts: [],
      connections: [],
      frames: [],
      media: [],
    },
  },
};

/** The airy grid gap; tight is tokens.css's default. */
const AIRY_GAP = ':root:root{--gap-grid:14px}';

export function isExternal(href: string): boolean {
  return /^https?:\/\//i.test(href);
}

/** A label in the visitor's language, else the site's, else any. */
function label(labels: Record<string, string>, lang: Language, fallback: string): string {
  const pick = (l: string) => labels[l]?.trim();
  return (
    pick(lang) ||
    pick(fallback) ||
    Object.values(labels)
      .find((v) => v.trim())
      ?.trim() ||
    ''
  );
}

function links(list: ApiLink[], lang: Language, fallback: string): SiteLink[] {
  return list
    .map((l) => ({
      label: label(l.labels, lang, fallback),
      href: l.url.trim(),
      external: isExternal(l.url.trim()),
      ...(l.icon ? { icon: l.icon, iconOnly: Boolean(l.icon_only) } : {}),
    }))
    .filter((l) => l.label && l.href);
}

export function siteFor(info: SiteInfo, lang: Language): Site {
  const fallback = isLanguage(info.language) ? info.language : 'en';
  // Legal links appear on every page when set; never otherwise.
  const legal: SiteLink[] = [];
  if (info.legal_notice_url.trim()) {
    legal.push({
      label: t(lang, 'footer.legal'),
      href: info.legal_notice_url.trim(),
      external: isExternal(info.legal_notice_url),
    });
  }
  if (info.privacy_url.trim()) {
    legal.push({
      label: t(lang, 'footer.privacy'),
      href: info.privacy_url.trim(),
      external: isExternal(info.privacy_url),
    });
  }
  const pickIntro = (l: string) => {
    const intro = info.intro[l];
    const filled = {
      label: intro?.label?.trim() ?? '',
      heading: intro?.heading?.trim() ?? '',
      text: intro?.text?.trim() ?? '',
    };
    return filled.label || filled.heading || filled.text ? filled : undefined;
  };
  const intro = pickIntro(lang) ?? pickIntro(fallback) ?? { label: '', heading: '', text: '' };
  return {
    name: info.name,
    language: fallback,
    subtitle: info.subtitle,
    logo: info.logo ?? undefined,
    icons: Object.fromEntries(
      Object.entries(info.icons).filter((e): e is [string, string] => typeof e[1] === 'string'),
    ),
    navLinks: links(info.header_links, lang, fallback),
    footerLinks: [...links(info.footer_links, lang, fallback), ...legal],
    legalLinks: legal,
    copyright: info.copyright_notice.trim() || `© ${new Date().getFullYear()} ${info.name}`,
    intro,
    privacyUrl: info.privacy_url.trim() || undefined,
    legalNoticeUrl: info.legal_notice_url.trim() || undefined,
    themeCss: [themeCss(info.theme), info.layout.grid_gap === 'airy' ? AIRY_GAP : '']
      .filter(Boolean)
      .join('\n'),
    layout: info.layout,
    colorMode:
      info.layout.color_mode === 'light' || info.layout.color_mode === 'dark'
        ? info.layout.color_mode
        : undefined,
    indexable: info.indexable,
    blockAiCrawlers: info.block_ai_crawlers,
    mostViewed: info.most_viewed,
    maintenance: info.maintenance,
    maintenanceMessage: label(info.maintenance_message, lang, fallback),
  };
}

/** The page URL of an album, with the secret when reached through an unlisted link. */
export function albumUrl(slug: string, secret?: string | null): string {
  return secret ? `/a/${slug}~${secret}` : `/a/${slug}`;
}

/** The page URL of a photo. */
export function photoUrl(slug: string, photo: string, secret?: string | null): string {
  return `${albumUrl(slug, secret)}/${photo}`;
}
