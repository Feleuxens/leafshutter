// Palettes and fonts: the built-in choices, contrast checks, and the CSS that
// applies a theme. Every font is served by this instance: bundled ones come
// with the build (Fontsource packages, SIL Open Font License), uploaded ones
// from /media/site/fonts/. Nothing is fetched from another server; the
// Content-Security-Policy (middleware.ts) would block it anyway.
import type { components } from '../api/schema';

export type Theme = components['schemas']['SiteTheme'];
export type Tokens = Record<Token, string>;

export const TOKENS = [
  'bg',
  'surface',
  'surface-2',
  'border',
  'text',
  'text-muted',
  'accent-select',
  'badge-hdr',
  'danger',
] as const;
export type Token = (typeof TOKENS)[number];

export interface Palette {
  id: string;
  light: Tokens;
  dark: Tokens;
}

/** Darkroom, the default, matches tokens.css; the others are alternatives. */
export const PALETTES: readonly Palette[] = [
  {
    id: 'darkroom',
    light: {
      bg: '#f6f6f4',
      surface: '#ffffff',
      'surface-2': '#ececea',
      border: '#e2e2e0',
      text: '#141414',
      'text-muted': '#5e5e5e',
      'accent-select': '#1d5fd6',
      'badge-hdr': '#8a5a00',
      danger: '#b42318',
    },
    dark: {
      bg: '#0d0d0e',
      surface: '#141415',
      'surface-2': '#1f1f21',
      border: '#242426',
      text: '#ededed',
      'text-muted': '#a8a8a8',
      'accent-select': '#4c8dff',
      'badge-hdr': '#ffd27a',
      danger: '#ff9b9b',
    },
  },
  {
    id: 'paper',
    light: {
      bg: '#f7f3ec',
      surface: '#fffdf8',
      'surface-2': '#ede6da',
      border: '#e2d9cb',
      text: '#1d1a16',
      'text-muted': '#5f564b',
      'accent-select': '#9a4a12',
      'badge-hdr': '#7d5300',
      danger: '#b3261e',
    },
    dark: {
      bg: '#14110e',
      surface: '#1b1814',
      'surface-2': '#27221c',
      border: '#2e2821',
      text: '#efe8de',
      'text-muted': '#b4a99a',
      'accent-select': '#e8955a',
      'badge-hdr': '#f2c879',
      danger: '#ff9e94',
    },
  },
  {
    id: 'slate',
    light: {
      bg: '#f3f5f8',
      surface: '#ffffff',
      'surface-2': '#e6eaf0',
      border: '#dbe1e8',
      text: '#111827',
      'text-muted': '#4f5b6b',
      'accent-select': '#1f5fd6',
      'badge-hdr': '#7f5300',
      danger: '#b42318',
    },
    dark: {
      bg: '#0e1218',
      surface: '#151a22',
      'surface-2': '#1e2530',
      border: '#263040',
      text: '#e7ecf3',
      'text-muted': '#9eabbc',
      'accent-select': '#6ea2ff',
      'badge-hdr': '#f5cf7a',
      danger: '#ff9b9b',
    },
  },
  {
    id: 'forest',
    light: {
      bg: '#f3f6f2',
      surface: '#fdfefc',
      'surface-2': '#e4ebe2',
      border: '#d7e0d4',
      text: '#142017',
      'text-muted': '#4b5a4e',
      'accent-select': '#1d6b45',
      'badge-hdr': '#765100',
      danger: '#b42318',
    },
    dark: {
      bg: '#0c120e',
      surface: '#131a15',
      'surface-2': '#1c261f',
      border: '#243128',
      text: '#e5eee7',
      'text-muted': '#9db3a3',
      'accent-select': '#5fd39a',
      'badge-hdr': '#f0cf7f',
      danger: '#ff9b9b',
    },
  },
];

export const DEFAULT_PALETTE = PALETTES[0];

export interface Font {
  id: string;
  label: string;
  /** The CSS font-family stack. */
  stack: string;
  /** Only one weight: for headings, not for text. */
  headingOnly?: boolean;
}

const SANS = "system-ui, -apple-system, 'Segoe UI', sans-serif";
const SERIF = "Georgia, 'Times New Roman', serif";

/** Bundled fonts (fonts.css imports them). All SIL Open Font License. */
export const FONTS: readonly Font[] = [
  { id: 'inter', label: 'Inter', stack: `'Inter Variable', 'Inter', ${SANS}` },
  { id: 'ibm-plex-sans', label: 'IBM Plex Sans', stack: `'IBM Plex Sans', ${SANS}` },
  { id: 'work-sans', label: 'Work Sans', stack: `'Work Sans Variable', ${SANS}` },
  { id: 'space-grotesk', label: 'Space Grotesk', stack: `'Space Grotesk Variable', ${SANS}` },
  { id: 'source-serif-4', label: 'Source Serif 4', stack: `'Source Serif 4 Variable', ${SERIF}` },
  { id: 'lora', label: 'Lora', stack: `'Lora Variable', ${SERIF}` },
  { id: 'fraunces', label: 'Fraunces', stack: `'Fraunces Variable', ${SERIF}` },
  {
    id: 'dm-serif-display',
    label: 'DM Serif Display',
    stack: `'DM Serif Display', ${SERIF}`,
    headingOnly: true,
  },
];

const HEX = /^#[0-9a-fA-F]{6}$/;
const UPLOADED_URL = /^\/media\/site\/fonts\/[0-9a-f]{32}\.woff2$/;
const UUID = /^[0-9a-fA-F-]{36}$/;

// --- Contrast -------------------------------------------------------------------

function luminance(hex: string): number {
  const channel = (i: number) => {
    const c = Number.parseInt(hex.slice(i, i + 2), 16) / 255;
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * channel(1) + 0.7152 * channel(3) + 0.0722 * channel(5);
}

export function contrast(a: string, b: string): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

/** `share` of `top` over `bottom`, as hex. */
function mix(top: string, bottom: string, share: number): string {
  const part = (s: string, i: number) => Number.parseInt(s.slice(i, i + 2), 16);
  return `#${[1, 3, 5]
    .map((i) => Math.round(part(top, i) * share + part(bottom, i) * (1 - share)))
    .map((n) => n.toString(16).padStart(2, '0'))
    .join('')}`;
}

export interface ContrastIssue {
  foreground: Token;
  background: Token | 'badge tint';
  ratio: number;
}

/** Text and background pairs the site uses, below 4.5:1. */
export function contrastIssues(tokens: Tokens): ContrastIssue[] {
  const pairs: [Token, Token][] = [
    ['text', 'bg'],
    ['text', 'surface'],
    ['text', 'surface-2'],
    ['text-muted', 'bg'],
    ['text-muted', 'surface'],
    ['text-muted', 'surface-2'],
    ['accent-select', 'bg'],
    ['accent-select', 'surface'],
    ['danger', 'bg'],
    ['danger', 'surface'],
  ];
  const issues: ContrastIssue[] = [];
  for (const [fg, bg] of pairs) {
    if (!HEX.test(tokens[fg]) || !HEX.test(tokens[bg])) continue;
    const ratio = contrast(tokens[fg], tokens[bg]);
    if (ratio < 4.5) issues.push({ foreground: fg, background: bg, ratio });
  }
  // The HDR badge: its colour on a 10 % tint of itself over the page.
  if (HEX.test(tokens['badge-hdr']) && HEX.test(tokens.bg)) {
    const ratio = contrast(tokens['badge-hdr'], mix(tokens['badge-hdr'], tokens.bg, 0.1));
    if (ratio < 4.5) issues.push({ foreground: 'badge-hdr', background: 'badge tint', ratio });
  }
  return issues;
}

// --- Applying a theme -----------------------------------------------------------

/** The palette a theme uses; custom colours fill in over Darkroom. */
export function resolvePalette(theme: Pick<Theme, 'palette' | 'custom_palette'>): Palette {
  if (theme.palette !== 'custom') {
    return PALETTES.find((p) => p.id === theme.palette) ?? DEFAULT_PALETTE;
  }
  const pick = (base: Tokens, custom: Record<string, string>): Tokens =>
    Object.fromEntries(
      TOKENS.map((t) => [t, HEX.test(custom[t] ?? '') ? custom[t].toLowerCase() : base[t]]),
    ) as Tokens;
  return {
    id: 'custom',
    light: pick(DEFAULT_PALETTE.light, theme.custom_palette.light),
    dark: pick(DEFAULT_PALETTE.dark, theme.custom_palette.dark),
  };
}

/** The family stack for a font setting, or undefined for an unknown font. */
export function fontStack(id: string, theme: Pick<Theme, 'uploaded_fonts'>): string | undefined {
  if (id.startsWith('upload:')) {
    const uuid = id.slice('upload:'.length);
    if (!UUID.test(uuid) || !theme.uploaded_fonts.some((f) => f.id === uuid)) return undefined;
    return `'${uploadedFamily(uuid)}', ${SANS}`;
  }
  return FONTS.find((f) => f.id === id)?.stack;
}

function uploadedFamily(uuid: string): string {
  return `ls-upload-${uuid.replaceAll('-', '')}`;
}

function declarations(tokens: Tokens): string {
  return TOKENS.filter((t) => HEX.test(tokens[t]))
    .map((t) => `--${t}:${tokens[t]};`)
    .join('');
}

/**
 * The CSS for a theme, or '' for the defaults (tokens.css already has them).
 * Only checked values get in: hex colours, known fonts, uploaded fonts by
 * their own address. `:root:root` outranks tokens.css whatever the order
 * the stylesheets end up in.
 */
export function themeCss(theme: Theme): string {
  const parts: string[] = [];
  const palette = resolvePalette(theme);
  if (palette !== DEFAULT_PALETTE) {
    parts.push(`:root:root{${declarations(palette.light)}}`);
    const dark = declarations(palette.dark);
    parts.push(`@media (prefers-color-scheme:dark){:root:root:not([data-mode=light]){${dark}}}`);
    parts.push(`:root:root[data-mode=dark]{${dark}}`);
  }
  const used = new Set([theme.fonts.heading, theme.fonts.text]);
  for (const font of theme.uploaded_fonts) {
    if (used.has(`upload:${font.id}`) && UUID.test(font.id) && UPLOADED_URL.test(font.url)) {
      parts.push(
        `@font-face{font-family:'${uploadedFamily(font.id)}';src:url('${font.url}') format('woff2');font-weight:100 900;font-display:swap}`,
      );
    }
  }
  // --font-heading follows --font-sans unless the heading font differs.
  const text = fontStack(theme.fonts.text, theme);
  const heading = fontStack(theme.fonts.heading, theme);
  const fonts = [
    text && theme.fonts.text !== 'inter' ? `--font-sans:${text};` : '',
    heading && theme.fonts.heading !== theme.fonts.text ? `--font-heading:${heading};` : '',
  ].join('');
  if (fonts) parts.push(`:root:root{${fonts}}`);
  return parts.join('\n');
}
