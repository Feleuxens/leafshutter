// Appearance: palette (built-in or custom, with contrast checks) and fonts
// (bundled or uploaded WOFF2), with a live preview of the start page.
// Unsaved changes survive switching tabs and reloading; leaving with them
// asks first.
import { useEffect, useMemo, useState, type ChangeEvent, type FormEvent } from 'react';

import { browserApi, csrfHeader } from '../../api/browser';
import type { components } from '../../api/schema';
import { t, type Language, type MessageKey } from '../../i18n';
import { encodePreview } from '../../lib/preview';
import {
  contrastIssues,
  DEFAULT_PALETTE,
  FONTS,
  PALETTES,
  resolvePalette,
  TOKENS,
  type Theme,
  type Token,
} from '../../lib/theme';

type Fonts = Theme['fonts'];
type Layout = components['schemas']['Layout'];
type Uploaded = Theme['uploaded_fonts'][number];

export interface AppearanceValues {
  palette: string;
  custom: { light: Record<string, string>; dark: Record<string, string> };
  fonts: Fonts;
  layout: Layout;
}

interface Props {
  lang: Language;
  initial: AppearanceValues;
  uploaded: Uploaded[];
  /** Public albums, for the banner. */
  albums: { id: string; title: string }[];
}

const STORAGE = 'ls-appearance-settings';
type Mode = 'light' | 'dark';

export function AppearanceSettings({ lang, initial, uploaded: initialUploaded, albums }: Props) {
  const tr = (key: MessageKey, values?: Record<string, string>) => t(lang, key, values);
  const [saved, setSaved] = useState(initial);
  const [values, setValues] = useState<AppearanceValues>(() => {
    try {
      const stored = sessionStorage.getItem(STORAGE);
      if (stored) {
        const draft = JSON.parse(stored) as { base: AppearanceValues; values: AppearanceValues };
        if (JSON.stringify(draft.base) === JSON.stringify(initial)) return draft.values;
      }
    } catch {
      // Unreadable draft: start from the saved values.
    }
    return initial;
  });
  const [uploaded, setUploaded] = useState(initialUploaded);
  const [status, setStatus] = useState<{ kind: 'ok' | 'error'; text: string }>();
  const [busy, setBusy] = useState(false);
  const [fontName, setFontName] = useState('');
  const [fontFile, setFontFile] = useState<File>();

  const dirty = JSON.stringify(values) !== JSON.stringify(saved);
  useEffect(() => {
    if (dirty) sessionStorage.setItem(STORAGE, JSON.stringify({ base: saved, values }));
    else sessionStorage.removeItem(STORAGE);
  }, [dirty, saved, values]);
  useEffect(() => {
    if (!dirty) return;
    const onLeave = (event: BeforeUnloadEvent) => {
      event.preventDefault();
      event.returnValue = '';
    };
    window.addEventListener('beforeunload', onLeave);
    return () => window.removeEventListener('beforeunload', onLeave);
  }, [dirty]);

  const theme: Theme = {
    palette: values.palette,
    custom_palette: values.custom,
    fonts: values.fonts,
    uploaded_fonts: uploaded,
  };
  const palette = resolvePalette(theme);
  const issues = { light: contrastIssues(palette.light), dark: contrastIssues(palette.dark) };
  const issueCount = issues.light.length + issues.dark.length;

  // The preview reloads shortly after the last change.
  const previewQuery = encodePreview({
    theme: { palette: values.palette, custom_palette: values.custom, fonts: values.fonts },
    layout: values.layout,
  });
  const [previewSrc, setPreviewSrc] = useState(`/?preview=${previewQuery}`);
  useEffect(() => {
    const timer = window.setTimeout(() => setPreviewSrc(`/?preview=${previewQuery}`), 400);
    return () => window.clearTimeout(timer);
  }, [previewQuery]);

  function choosePalette(id: string) {
    if (
      id === 'custom' &&
      Object.keys(values.custom.light).length + Object.keys(values.custom.dark).length === 0
    ) {
      // Start the custom palette from the one chosen so far.
      const base = PALETTES.find((p) => p.id === values.palette) ?? DEFAULT_PALETTE;
      setValues((v) => ({
        ...v,
        palette: id,
        custom: { light: { ...base.light }, dark: { ...base.dark } },
      }));
      return;
    }
    setValues((v) => ({ ...v, palette: id }));
  }

  function setColour(mode: Mode, token: Token, value: string) {
    setValues((v) => ({
      ...v,
      custom: { ...v.custom, [mode]: { ...palette[mode], ...v.custom[mode], [token]: value } },
    }));
  }

  async function save(event: FormEvent) {
    event.preventDefault();
    if (
      issueCount > 0 &&
      !window.confirm(tr('appearance.contrastConfirm', { count: String(issueCount) }))
    )
      return;
    setBusy(true);
    setStatus(undefined);
    const header = await csrfHeader();
    const changes: [string, unknown][] = [];
    if (values.palette !== saved.palette) changes.push(['theme.palette', values.palette]);
    if (JSON.stringify(values.custom) !== JSON.stringify(saved.custom))
      changes.push(['theme.custom_palette', values.custom]);
    if (JSON.stringify(values.fonts) !== JSON.stringify(saved.fonts))
      changes.push(['theme.fonts', values.fonts]);
    if (JSON.stringify(values.layout) !== JSON.stringify(saved.layout))
      changes.push(['site.layout', values.layout]);
    for (const [key, value] of changes) {
      const { response, error } = await browserApi()
        .PUT('/api/v1/admin/settings/{key}', {
          params: { path: { key }, header },
          body: { value: value as never },
        })
        .catch(() => ({ response: undefined, error: { message: '' } }));
      if (!response?.ok) {
        setStatus({ kind: 'error', text: `${tr('settings.failed')} ${error?.message ?? ''}` });
        setBusy(false);
        return;
      }
    }
    sessionStorage.removeItem(STORAGE);
    setSaved(values);
    setStatus({ kind: 'ok', text: tr('site.saved') });
    setBusy(false);
  }

  async function uploadFont() {
    if (!fontFile || !fontName.trim()) {
      setStatus({ kind: 'error', text: tr('appearance.fontNeeds') });
      return;
    }
    const response = await fetch(
      `/api/v1/admin/fonts?name=${encodeURIComponent(fontName.trim())}`,
      {
        method: 'POST',
        headers: {
          'X-CSRF-Token': (await csrfHeader())['X-CSRF-Token'],
          'Content-Type': 'font/woff2',
        },
        body: fontFile,
      },
    ).catch(() => undefined);
    const body = await response?.json().catch(() => undefined);
    if (!response?.ok) {
      setStatus({ kind: 'error', text: body?.message ?? tr('appearance.fontFailed') });
      return;
    }
    setUploaded((list) => [...list, body as Uploaded]);
    setFontName('');
    setFontFile(undefined);
    setStatus({ kind: 'ok', text: tr('appearance.fontAdded', { name: (body as Uploaded).name }) });
  }

  async function deleteFont(font: Uploaded) {
    const { response, error } = await browserApi()
      .DELETE('/api/v1/admin/fonts/{id}', {
        params: { path: { id: font.id }, header: await csrfHeader() },
      })
      .catch(() => ({ response: undefined, error: { message: '' } }));
    if (!response?.ok) {
      setStatus({ kind: 'error', text: error?.message || tr('appearance.fontFailed') });
      return;
    }
    setUploaded((list) => list.filter((f) => f.id !== font.id));
  }

  const fontOptions = useMemo(
    () => [
      ...FONTS.map((f) => ({ id: f.id, label: f.label, headingOnly: f.headingOnly })),
      ...uploaded.map((f) => ({
        id: `upload:${f.id}`,
        label: `${f.name} (${tr('appearance.uploaded')})`,
        headingOnly: false,
      })),
    ],
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [uploaded, lang],
  );
  const setLayout = (change: Partial<Layout>) =>
    setValues((v) => ({ ...v, layout: { ...v.layout, ...change } }));
  const choice = <K extends keyof Layout>(key: K, options: string[]) => (
    <div
      className="ls-segmented"
      role="radiogroup"
      aria-label={tr(`layout.${String(key)}` as MessageKey)}
    >
      {options.map((option) => (
        <label key={option}>
          <input
            type="radio"
            name={String(key)}
            checked={values.layout[key] === option}
            onChange={() => setLayout({ [key]: option } as Partial<Layout>)}
          />
          <span>{tr(`layout.${String(key)}.${option}` as MessageKey)}</span>
        </label>
      ))}
    </div>
  );
  const inUse = new Set([
    saved.fonts.heading,
    saved.fonts.text,
    values.fonts.heading,
    values.fonts.text,
  ]);

  return (
    <div className="ls-appearance">
      <form className="ls-settings" onSubmit={(e) => void save(e)} noValidate>
        <section className="ls-card ls-settings-card">
          <h2>{tr('layout.title')}</h2>
          <div className="ls-layout-options">
            <div className="ls-field">
              <span className="ls-field-label">{tr('layout.color_mode')}</span>
              {choice('color_mode', ['system', 'light', 'dark'])}
            </div>
            <div className="ls-field">
              <span className="ls-field-label">{tr('layout.banner')}</span>
              {choice('banner', ['newest', 'album', 'off'])}
              {values.layout.banner === 'album' && (
                <select
                  aria-label={tr('layout.bannerAlbum')}
                  value={values.layout.banner_album ?? ''}
                  onChange={(e) => setLayout({ banner_album: e.target.value || null })}
                >
                  <option value="">{tr('layout.bannerAlbum')}</option>
                  {albums.map((a) => (
                    <option key={a.id} value={a.id}>
                      {a.title}
                    </option>
                  ))}
                </select>
              )}
            </div>
            <div className="ls-field">
              <span className="ls-field-label">{tr('layout.tile_titles')}</span>
              {choice('tile_titles', ['over', 'below'])}
            </div>
            <div className="ls-field">
              <span className="ls-field-label">{tr('layout.grid_gap')}</span>
              {choice('grid_gap', ['tight', 'airy'])}
            </div>
            <div className="ls-field">
              <span className="ls-field-label">{tr('layout.pagination')}</span>
              {choice('pagination', ['endless', 'pages'])}
            </div>
            <label className="ls-check">
              <input
                type="checkbox"
                checked={values.layout.category_filter}
                onChange={(e) => setLayout({ category_filter: e.target.checked })}
              />
              <span>
                {tr('layout.category_filter')}
                <small className="ls-field-hint">{tr('layout.categoryHint')}</small>
              </span>
            </label>
          </div>
        </section>

        <section className="ls-card ls-settings-card">
          <h2>{tr('appearance.palette')}</h2>
          <div
            className="ls-palette-choices"
            role="radiogroup"
            aria-label={tr('appearance.palette')}
          >
            {[...PALETTES.map((p) => p.id), 'custom'].map((id) => {
              const p =
                id === 'custom'
                  ? resolvePalette({ palette: 'custom', custom_palette: values.custom })
                  : PALETTES.find((x) => x.id === id)!;
              return (
                <label key={id} className="ls-palette-choice">
                  <input
                    type="radio"
                    name="palette"
                    value={id}
                    checked={values.palette === id}
                    onChange={() => choosePalette(id)}
                  />
                  <span className="ls-palette-name">
                    {tr(`appearance.palette.${id}` as MessageKey)}
                  </span>
                  <span className="ls-swatches" aria-hidden="true">
                    {(['light', 'dark'] as const).map((mode) => (
                      <span
                        key={mode}
                        className="ls-swatch"
                        style={{
                          background: p[mode].bg,
                          color: p[mode].text,
                          borderColor: p[mode].border,
                        }}
                      >
                        Aa
                        <i style={{ background: p[mode]['accent-select'] }} />
                      </span>
                    ))}
                  </span>
                </label>
              );
            })}
          </div>

          {values.palette === 'custom' && (
            <div className="ls-custom-palette">
              {(['light', 'dark'] as const).map((mode) => (
                <fieldset key={mode} className="ls-colour-set">
                  <legend>{tr(`appearance.mode.${mode}` as MessageKey)}</legend>
                  {TOKENS.map((token) => (
                    <label key={token} className="ls-colour">
                      <input
                        type="color"
                        value={palette[mode][token]}
                        onChange={(e: ChangeEvent<HTMLInputElement>) =>
                          setColour(mode, token, e.target.value)
                        }
                      />
                      <code>--{token}</code>
                    </label>
                  ))}
                </fieldset>
              ))}
            </div>
          )}

          {issueCount > 0 && (
            <div className="ls-contrast-issues" role="alert">
              <p>{tr('appearance.contrastIntro')}</p>
              <ul>
                {(['light', 'dark'] as const).flatMap((mode) =>
                  issues[mode].map((issue) => (
                    <li key={`${mode}-${issue.foreground}-${issue.background}`}>
                      {tr(`appearance.mode.${mode}` as MessageKey)}:{' '}
                      <code>--{issue.foreground}</code> {tr('appearance.on')}{' '}
                      <code>
                        {issue.background === 'badge tint'
                          ? tr('appearance.badgeTint')
                          : `--${issue.background}`}
                      </code>
                      : {issue.ratio.toFixed(2)} : 1
                    </li>
                  )),
                )}
              </ul>
            </div>
          )}
        </section>

        <section className="ls-card ls-settings-card">
          <h2>{tr('appearance.fonts')}</h2>
          <p className="ls-field-hint">{tr('appearance.fontsHint')}</p>
          <div className="ls-settings-grid">
            {(['heading', 'text'] as const).map((slot) => (
              <label key={slot} className="ls-field">
                <span className="ls-field-label">
                  {tr(`appearance.font.${slot}` as MessageKey)}
                </span>
                <select
                  value={values.fonts[slot]}
                  onChange={(e) =>
                    setValues((v) => ({ ...v, fonts: { ...v.fonts, [slot]: e.target.value } }))
                  }
                >
                  {fontOptions
                    .filter((f) => slot === 'heading' || !f.headingOnly)
                    .map((f) => (
                      <option key={f.id} value={f.id}>
                        {f.label}
                      </option>
                    ))}
                </select>
              </label>
            ))}
          </div>
          <h3 className="ls-subheading">{tr('appearance.uploadFont')}</h3>
          <div className="ls-font-upload">
            <label className="ls-field">
              <span className="ls-field-label">{tr('appearance.fontName')}</span>
              <input
                value={fontName}
                maxLength={60}
                onChange={(e) => setFontName(e.target.value)}
              />
            </label>
            <label className="ls-field">
              <span className="ls-field-label">{tr('appearance.fontFile')}</span>
              <input
                type="file"
                accept=".woff2,font/woff2"
                onChange={(e) => setFontFile(e.target.files?.[0])}
              />
            </label>
            <button
              type="button"
              className="ls-button ls-button--secondary"
              onClick={() => void uploadFont()}
            >
              {tr('site.upload')}
            </button>
          </div>
          {uploaded.length > 0 && (
            <ul className="ls-font-list">
              {uploaded.map((font) => (
                <li key={font.id}>
                  <span>{font.name}</span>
                  <button
                    type="button"
                    className="ls-button ls-button--danger"
                    disabled={inUse.has(`upload:${font.id}`)}
                    title={inUse.has(`upload:${font.id}`) ? tr('appearance.fontInUse') : undefined}
                    onClick={() => void deleteFont(font)}
                  >
                    {tr('site.links.remove')}
                  </button>
                </li>
              ))}
            </ul>
          )}
        </section>

        <p
          className={status?.kind === 'error' ? 'ls-form-error' : 'ls-settings-status'}
          role="status"
        >
          {status?.text}
        </p>
        <div className="ls-settings-actions">
          <span className="ls-settings-dirty" aria-live="polite">
            {dirty ? tr('appearance.unsavedPreview') : ''}
          </span>
          <button type="submit" className="ls-button ls-button--primary" disabled={busy || !dirty}>
            {busy ? tr('settings.saving') : tr('settings.save')}
          </button>
        </div>
      </form>

      <aside className="ls-preview" aria-label={tr('appearance.preview')}>
        <h2>{tr('appearance.preview')}</h2>
        <iframe src={previewSrc} title={tr('appearance.preview')} loading="lazy" />
      </aside>
    </div>
  );
}
