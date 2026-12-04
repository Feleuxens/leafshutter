import { describe, expect, it } from 'vitest';

import {
  contrast,
  contrastIssues,
  DEFAULT_PALETTE,
  FONTS,
  PALETTES,
  resolvePalette,
  themeCss,
  type Theme,
} from './theme';

const theme = (change: Partial<Theme> = {}): Theme => ({
  palette: 'darkroom',
  custom_palette: { light: {}, dark: {} },
  fonts: { heading: 'inter', text: 'inter' },
  uploaded_fonts: [],
  ...change,
});

describe('palettes', () => {
  it('every built-in palette keeps text readable in both modes', () => {
    for (const palette of PALETTES) {
      for (const mode of ['light', 'dark'] as const) {
        expect(contrastIssues(palette[mode]), `${palette.id} ${mode}`).toEqual([]);
      }
    }
  });

  it('flags pairs below 4.5:1', () => {
    const grey = { ...DEFAULT_PALETTE.light, 'text-muted': '#9a9a9a' };
    const issues = contrastIssues(grey);
    expect(issues.map((i) => `${i.foreground}/${i.background}`)).toEqual([
      'text-muted/bg',
      'text-muted/surface',
      'text-muted/surface-2',
    ]);
    expect(contrast('#000000', '#ffffff')).toBeCloseTo(21);
  });

  it('custom colours fill in over Darkroom and ignore anything but #rrggbb', () => {
    const p = resolvePalette(
      theme({
        palette: 'custom',
        custom_palette: { light: { bg: '#FAFAFA', text: 'red;}*{x:1' }, dark: {} },
      }),
    );
    expect(p.light.bg).toBe('#fafafa');
    expect(p.light.text).toBe(DEFAULT_PALETTE.light.text);
    expect(p.dark).toEqual(DEFAULT_PALETTE.dark);
  });
});

describe('theme CSS', () => {
  it('is empty for the defaults', () => {
    expect(themeCss(theme())).toBe('');
  });

  it('sets the palette for both modes and the forced modes', () => {
    const css = themeCss(theme({ palette: 'paper' }));
    expect(css).toContain(':root:root{--bg:#f7f3ec;');
    expect(css).toContain(
      '@media (prefers-color-scheme:dark){:root:root:not([data-mode=light]){--bg:#14110e;',
    );
    expect(css).toContain(':root:root[data-mode=dark]{--bg:#14110e;');
  });

  it('uses only known fonts, and uploaded ones from this site', () => {
    expect(themeCss(theme({ fonts: { heading: 'fraunces', text: 'inter' } }))).toBe(
      `:root:root{--font-heading:${FONTS.find((f) => f.id === 'fraunces')!.stack};}`,
    );
    expect(themeCss(theme({ fonts: { heading: 'comic-sans', text: 'inter' } }))).toBe('');
    const id = '0190d7a4-1f2b-7c3d-8e4f-5a6b7c8d9e0f';
    const uploaded = [
      { id, name: 'Studio', url: `/media/site/fonts/${id.replaceAll('-', '')}.woff2` },
    ];
    const css = themeCss(
      theme({ fonts: { heading: `upload:${id}`, text: 'inter' }, uploaded_fonts: uploaded }),
    );
    expect(css).toContain(
      `src:url('/media/site/fonts/${id.replaceAll('-', '')}.woff2') format('woff2')`,
    );
    const elsewhere = [{ id, name: 'Evil', url: 'https://fonts.example/evil.woff2' }];
    const blocked = themeCss(
      theme({ fonts: { heading: `upload:${id}`, text: 'inter' }, uploaded_fonts: elsewhere }),
    );
    expect(blocked).not.toContain('fonts.example');
  });
});
