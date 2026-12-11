import { describe, expect, it } from 'vitest';

import { DEFAULT_SITE, siteFor, type SiteInfo } from './site';

describe('site view', () => {
  it('shows nothing personal on a fresh site', () => {
    const s = siteFor(DEFAULT_SITE, 'de');
    expect(s.name).toBe('Leafshutter');
    expect(s.navLinks).toEqual([]);
    expect(s.footerLinks).toEqual([]);
    expect(s.legalLinks).toEqual([]);
    expect(s.copyright).toBe(`© ${new Date().getFullYear()} Leafshutter`);
    expect(s.intro).toEqual({ label: '', heading: '', text: '' });
  });

  it('picks labels and intro in the visitor’s language, then the default', () => {
    const info: SiteInfo = {
      ...DEFAULT_SITE,
      language: 'de',
      header_links: [
        { url: 'https://example.org', labels: { en: 'Home', de: 'Start' } },
        { url: '/a/news', labels: { de: 'Neues' } as Record<string, string> },
        { url: '/x', labels: {} as Record<string, string> },
      ],
      intro: {
        de: { label: 'Fotografie', heading: '', text: '' },
        en: { label: '', heading: '', text: ' ' },
      },
    };
    const en = siteFor(info, 'en');
    expect(en.navLinks).toEqual([
      { label: 'Home', href: 'https://example.org', external: true },
      { label: 'Neues', href: '/a/news', external: false },
    ]);
    expect(en.intro.label).toBe('Fotografie');
  });

  it('keeps icons, and shows a link as icon only only when it has an icon', () => {
    const s = siteFor(
      {
        ...DEFAULT_SITE,
        header_links: [
          {
            url: 'https://www.instagram.com/example',
            labels: { en: 'Instagram' },
            icon: 'instagram',
            icon_only: true,
          },
          { url: 'mailto:studio@example.org', labels: { en: 'Email' }, icon: 'email' },
          { url: '/about', labels: { en: 'About' }, icon_only: true },
        ],
      },
      'en',
    );
    expect(s.navLinks).toEqual([
      {
        label: 'Instagram',
        href: 'https://www.instagram.com/example',
        external: true,
        icon: 'instagram',
        iconOnly: true,
      },
      {
        label: 'Email',
        href: 'mailto:studio@example.org',
        external: false,
        icon: 'email',
        iconOnly: false,
      },
      { label: 'About', href: '/about', external: false },
    ]);
  });

  it('adds legal links only when set', () => {
    const s = siteFor({ ...DEFAULT_SITE, privacy_url: 'https://example.org/privacy' }, 'en');
    expect(s.footerLinks).toEqual([
      { label: 'Privacy policy', href: 'https://example.org/privacy', external: true },
    ]);
    expect(s.privacyUrl).toBe('https://example.org/privacy');
    expect(s.legalLinks).toEqual(s.footerLinks);
  });

  it('puts the legal links after the operator’s own footer links', () => {
    const s = siteFor(
      {
        ...DEFAULT_SITE,
        footer_links: [{ url: '/a/about', labels: { en: 'About' } }],
        legal_notice_url: '/imprint',
        privacy_url: '/privacy',
      },
      'en',
    );
    expect(s.legalLinks.map((l) => l.label)).toEqual(['Legal notice', 'Privacy policy']);
    expect(s.footerLinks.map((l) => l.label)).toEqual(['About', 'Legal notice', 'Privacy policy']);
  });
});
