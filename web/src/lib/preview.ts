// The live preview in the admin area: the settings page loads the site in a
// frame with ?preview=…, carrying the unsaved settings. Only admins get them
// applied (middleware.ts); everyone else sees the saved site.
import type { SiteInfo } from '../site';

export type Preview = { theme?: Partial<SiteInfo['theme']> };

export function encodePreview(preview: Preview): string {
  const bytes = new TextEncoder().encode(JSON.stringify(preview));
  let binary = '';
  for (const b of bytes) binary += String.fromCharCode(b);
  return btoa(binary).replaceAll('+', '-').replaceAll('/', '_').replace(/=+$/, '');
}

export function decodePreview(value: string | null): Preview | undefined {
  if (!value || value.length > 20_000) return undefined;
  try {
    const binary = atob(value.replaceAll('-', '+').replaceAll('_', '/'));
    const parsed: unknown = JSON.parse(
      new TextDecoder().decode(Uint8Array.from(binary, (c) => c.charCodeAt(0))),
    );
    return parsed && typeof parsed === 'object' ? (parsed as Preview) : undefined;
  } catch {
    return undefined;
  }
}

/** The site with the preview's settings; unknown keys are ignored, and the
 * theme's values are checked again where they turn into CSS. */
export function applyPreview(info: SiteInfo, preview: Preview): SiteInfo {
  const theme = { ...info.theme };
  const t = preview.theme ?? {};
  if (typeof t.palette === 'string') theme.palette = t.palette;
  if (t.custom_palette && typeof t.custom_palette === 'object') {
    theme.custom_palette = {
      light: { ...(t.custom_palette.light ?? {}) },
      dark: { ...(t.custom_palette.dark ?? {}) },
    };
  }
  if (t.fonts && typeof t.fonts.heading === 'string' && typeof t.fonts.text === 'string') {
    theme.fonts = { heading: t.fonts.heading, text: t.fonts.text };
  }
  return { ...info, theme };
}
