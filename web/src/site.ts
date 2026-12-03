// The site's identity and links. They come from the branding settings
// (#76, #78) once those exist; until then, these defaults.
export interface SiteLink {
  label: string;
  href: string;
}

export interface Site {
  name: string;
  logo?: string;
  navLinks: SiteLink[];
  footerLinks: SiteLink[];
  copyright: string;
  /** Optional intro above the album grid (#77); hidden when empty. */
  intro: { label: string; heading: string; text: string };
}

export function site(): Site {
  const name = 'Leafshutter';
  return {
    name,
    navLinks: [],
    footerLinks: [],
    copyright: `© ${new Date().getFullYear()} ${name}`,
    intro: { label: '', heading: '', text: '' },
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
