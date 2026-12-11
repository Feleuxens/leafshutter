// Site settings: identity (name, logo, favicon, language, copyright), the
// start page's intro per language, header and footer links, the legal links
// and HDR delivery. Links and legal links can point to a page from
// Settings → Pages (#83), which fills in its address. Links can show an
// icon, which the address suggests, before their label or alone. Each section saves the settings that changed; logo and favicon
// upload on their own and are processed by the worker. Unsaved changes
// survive switching tabs and reloading, and leaving with them asks first.
import { useEffect, useMemo, useRef, useState, type SubmitEvent } from 'react';

import { useDraft } from '../../admin/draft';
import { browserApi, csrfHeader, saveSetting, sendFile } from '../../api/browser';
import type { components } from '../../api/schema';
import { messages, t, type Language, type MessageKey } from '../../i18n';
import { followIcon } from '../../lib/link-icons';
import { LinkIconFields } from './LinkIconFields';
import { StatusLine, type Status } from './StatusLine';

type Intro = components['schemas']['Intro'];
type Link = components['schemas']['SiteLink'];
type SiteInfo = components['schemas']['SiteInfo'];
type Asset = components['schemas']['BrandingAsset'];

/** A page from Settings → Pages, to link to. */
export interface PageChoice {
  slug: string;
  titles: Record<string, string>;
}

export interface SiteValues {
  'site.name': string;
  'site.subtitle': string;
  'site.language': string;
  'site.copyright_notice': string;
  'site.copyright_url': string;
  'site.intro': Record<string, Intro>;
  'site.header_links': Link[];
  'site.footer_links': Link[];
  'site.legal_notice_url': string;
  'site.privacy_url': string;
  'media.hdr_delivery': boolean;
}

type Key = keyof SiteValues;
const LANGUAGES = Object.keys(messages) as Language[];
const STORAGE = 'ls-site-settings';

interface Props {
  lang: Language;
  initial: SiteValues;
  site: SiteInfo;
  assets: Asset[];
  origin: string;
  pages: PageChoice[];
}

export function SiteSettings({
  lang,
  initial,
  site: initialSite,
  assets: initialAssets,
  origin,
  pages,
}: Props) {
  const tr = (key: MessageKey, values?: Record<string, string>) => t(lang, key, values);
  const { values, setValues, saved, setSaved } = useDraft(STORAGE, initial);
  const [status, setStatus] = useState<Status>();
  const [busy, setBusy] = useState(false);
  const [site, setSite] = useState(initialSite);
  const [assets, setAssets] = useState(initialAssets);
  const [introLang, setIntroLang] = useState<Language>(lang);

  const changed = useMemo(
    () =>
      (Object.keys(values) as Key[]).filter(
        (k) => JSON.stringify(values[k]) !== JSON.stringify(saved[k]),
      ),
    [values, saved],
  );
  const dirty = changed.length > 0;

  const set = <K extends Key>(key: K, value: SiteValues[K]) =>
    setValues((v) => ({ ...v, [key]: value }));

  async function save(event: SubmitEvent) {
    event.preventDefault();
    setBusy(true);
    setStatus(undefined);
    for (const key of changed) {
      const error = await saveSetting(key, values[key]);
      if (error !== undefined) {
        setStatus({
          kind: 'error',
          text: `${tr(`site.label.${key.replace(/^site\./, '')}` as MessageKey)}: ${error || tr('settings.failed')}`,
        });
        setBusy(false);
        return;
      }
      setSaved((s) => ({ ...s, [key]: values[key] }));
    }
    setStatus({ kind: 'ok', text: tr('site.saved') });
    setBusy(false);
  }

  // --- Logo and favicon ---------------------------------------------------

  const polling = assets.some((a) => a.status === 'processing');
  useEffect(() => {
    if (!polling) return;
    const timer = window.setInterval(async () => {
      const { data } = await browserApi()
        .GET('/api/v1/admin/branding')
        .catch(() => ({ data: undefined }));
      if (!data) return;
      setAssets(data);
      if (!data.some((a) => a.status === 'processing')) {
        const fresh = await browserApi()
          .GET('/api/v1/site')
          .catch(() => ({ data: undefined }));
        if (fresh.data) setSite(fresh.data);
      }
    }, 1000);
    return () => window.clearInterval(timer);
  }, [polling]);

  async function upload(kind: 'logo' | 'favicon', file: File) {
    setStatus(undefined);
    const sent = await sendFile('PUT', `/api/v1/admin/branding/${kind}`, file);
    if (!sent.ok) {
      setStatus({ kind: 'error', text: sent.message ?? tr('site.uploadFailed') });
      return;
    }
    setAssets((list) => [
      ...list.filter((a) => a.kind !== kind),
      { kind, status: 'processing', error: null },
    ]);
  }

  async function remove(kind: 'logo' | 'favicon') {
    await browserApi()
      .DELETE('/api/v1/admin/branding/{kind}', {
        params: { path: { kind }, header: await csrfHeader() },
      })
      .catch(() => undefined);
    setAssets((list) => list.filter((a) => a.kind !== kind));
    const fresh = await browserApi()
      .GET('/api/v1/site')
      .catch(() => ({ data: undefined }));
    if (fresh.data) setSite(fresh.data);
  }

  const assetState = (kind: string) => assets.find((a) => a.kind === kind);

  // --- Links ----------------------------------------------------------------

  const pageTitle = (page: PageChoice) =>
    page.titles[lang] ?? Object.values(page.titles)[0] ?? page.slug;

  /** A choice of the site's pages that fills in an address; nothing
   * without pages. */
  function pagePicker(url: string, label: string, pick: (page: PageChoice) => void) {
    if (pages.length === 0) return null;
    const current = pages.find((p) => `/p/${p.slug}` === url.trim());
    return (
      <select
        className="ls-page-picker"
        aria-label={label}
        value={current?.slug ?? ''}
        onChange={(e) => {
          const page = pages.find((p) => p.slug === e.target.value);
          if (page) pick(page);
        }}
      >
        <option value="">{tr('site.links.choosePage')}</option>
        {pages.map((p) => (
          <option key={p.slug} value={p.slug}>
            {pageTitle(p)}
          </option>
        ))}
      </select>
    );
  }

  /** A link with an icon, or without the icon fields when it has none, so
   * links without icons are stored as before. */
  function setIcon(link: Link, icon: Link['icon'], iconOnly = false): Link {
    const rest: Link = { url: link.url, labels: link.labels };
    return icon ? { ...rest, icon, ...(iconOnly ? { icon_only: true } : {}) } : rest;
  }

  /** `link` with its icon following an address that changed from `before`. */
  function withIcon(link: Link, icon: Link['icon'], before: string): Link {
    const next = followIcon(icon, before, link.url);
    return setIcon(link, next, next === icon ? link.icon_only : false);
  }

  function linkList(field: 'site.header_links' | 'site.footer_links') {
    const list = values[field];
    const update = (next: Link[]) => set(field, next);
    return (
      <div className="ls-link-list">
        {list.length === 0 && <p className="ls-field-hint">{tr('site.links.none')}</p>}
        {list.map((link, i) => (
          <fieldset key={i} className="ls-link-row">
            <legend className="ls-visually-hidden">
              {tr('site.links.link', { n: String(i + 1) })}
            </legend>
            <label className="ls-field ls-link-url">
              <span className="ls-field-label">{tr('site.links.url')}</span>
              <input
                value={link.url}
                inputMode="url"
                placeholder="https://"
                onChange={(e) =>
                  update(
                    list.map((l, j) =>
                      j === i ? withIcon({ ...l, url: e.target.value }, l.icon, l.url) : l,
                    ),
                  )
                }
              />
              {pagePicker(link.url, tr('site.links.choosePageFor', { n: String(i + 1) }), (page) =>
                update(
                  list.map((l, j) =>
                    j === i
                      ? {
                          ...withIcon({ ...l, url: `/p/${page.slug}` }, l.icon, l.url),
                          // Empty labels take the page's titles.
                          labels: Object.fromEntries(
                            LANGUAGES.map((language) => [
                              language,
                              l.labels[language]?.trim() || page.titles[language] || '',
                            ]),
                          ),
                        }
                      : l,
                  ),
                ),
              )}
            </label>
            {LANGUAGES.map((l) => (
              <label key={l} className="ls-field">
                <span className="ls-field-label">
                  {tr('site.links.label', { language: l.toUpperCase() })}
                </span>
                <input
                  value={link.labels[l] ?? ''}
                  maxLength={60}
                  onChange={(e) =>
                    update(
                      list.map((x, j) =>
                        j === i ? { ...x, labels: { ...x.labels, [l]: e.target.value } } : x,
                      ),
                    )
                  }
                />
              </label>
            ))}
            <div className="ls-link-tools">
              <button
                type="button"
                className="ls-button ls-button--secondary ls-button--icon"
                disabled={i === 0}
                aria-label={tr('site.links.up')}
                onClick={() =>
                  update(list.map((x, j) => (j === i - 1 ? list[i] : j === i ? list[i - 1] : x)))
                }
              >
                ↑
              </button>
              <button
                type="button"
                className="ls-button ls-button--secondary ls-button--icon"
                disabled={i === list.length - 1}
                aria-label={tr('site.links.down')}
                onClick={() =>
                  update(list.map((x, j) => (j === i + 1 ? list[i] : j === i ? list[i + 1] : x)))
                }
              >
                ↓
              </button>
              <button
                type="button"
                className="ls-button ls-button--danger"
                onClick={() => update(list.filter((_, j) => j !== i))}
              >
                {tr('site.links.remove')}
              </button>
            </div>
            <LinkIconFields
              lang={lang}
              icon={link.icon}
              iconOnly={link.icon_only}
              onChange={(icon, iconOnly) =>
                update(list.map((l, j) => (j === i ? setIcon(l, icon, iconOnly) : l)))
              }
            />
          </fieldset>
        ))}
        <button
          type="button"
          className="ls-button ls-button--secondary"
          disabled={list.length >= 12}
          onClick={() => update([...list, { url: '', labels: {} }])}
        >
          + {tr('site.links.add')}
        </button>
      </div>
    );
  }

  const intro = values['site.intro'][introLang] ?? { label: '', heading: '', text: '' };
  const setIntro = (change: Partial<Intro>) =>
    set('site.intro', {
      ...values['site.intro'],
      [introLang]: { label: '', heading: '', text: '', ...intro, ...change },
    });
  const logoState = assetState('logo');
  const iconState = assetState('favicon');
  const logoInput = useRef<HTMLInputElement>(null);
  const iconInput = useRef<HTMLInputElement>(null);

  return (
    <form className="ls-settings" onSubmit={(e) => void save(e)} noValidate>
      <section className="ls-card ls-settings-card">
        <h2>{tr('site.identity')}</h2>
        <div className="ls-settings-grid">
          <label className="ls-field">
            <span className="ls-field-label">{tr('site.label.name')}</span>
            <input
              value={values['site.name']}
              maxLength={100}
              onChange={(e) => set('site.name', e.target.value)}
            />
          </label>
          <label className="ls-field">
            <span className="ls-field-label">{tr('site.label.subtitle')}</span>
            <input
              value={values['site.subtitle']}
              maxLength={200}
              onChange={(e) => set('site.subtitle', e.target.value)}
            />
          </label>
          <label className="ls-field">
            <span className="ls-field-label">{tr('site.label.language')}</span>
            <select
              value={values['site.language']}
              onChange={(e) => set('site.language', e.target.value)}
            >
              {LANGUAGES.map((l) => (
                <option key={l} value={l}>
                  {tr(`site.language.${l}` as MessageKey)}
                </option>
              ))}
            </select>
            <span className="ls-field-hint">{tr('site.hint.language')}</span>
          </label>
          <label className="ls-field">
            <span className="ls-field-label">{tr('site.label.copyright_notice')}</span>
            <input
              value={values['site.copyright_notice']}
              maxLength={300}
              placeholder={`© ${new Date().getFullYear()} ${values['site.name']}`}
              onChange={(e) => set('site.copyright_notice', e.target.value)}
            />
            <span className="ls-field-hint">{tr('site.hint.copyright')}</span>
          </label>
          <label className="ls-field ls-settings-wide">
            <span className="ls-field-label">{tr('site.label.copyright_url')}</span>
            <input
              value={values['site.copyright_url']}
              inputMode="url"
              placeholder={origin}
              onChange={(e) => set('site.copyright_url', e.target.value)}
            />
            <span className="ls-field-hint">{tr('site.hint.copyrightUrl')}</span>
          </label>
        </div>

        <div className="ls-asset-row">
          <div className="ls-asset">
            <h3>{tr('site.logo')}</h3>
            <div className="ls-asset-preview ls-asset-preview--logo">
              {site.logo ? (
                <img src={site.logo.url} alt="" />
              ) : (
                <span className="ls-site-name">{site.name}</span>
              )}
            </div>
            <p className="ls-field-hint">{tr('site.hint.logo')}</p>
            <AssetStatus state={logoState} tr={tr} />
            <div className="ls-admin-actions">
              <button
                type="button"
                className="ls-button ls-button--secondary"
                onClick={() => logoInput.current?.click()}
              >
                {tr('site.upload')}
              </button>
              {site.logo && (
                <button
                  type="button"
                  className="ls-button ls-button--danger"
                  onClick={() => void remove('logo')}
                >
                  {tr('site.useText')}
                </button>
              )}
            </div>
            <input
              ref={logoInput}
              type="file"
              hidden
              accept="image/png,image/webp,image/svg+xml,.svg"
              onChange={(e) => {
                const file = e.target.files?.[0];
                if (file) void upload('logo', file);
                e.target.value = '';
              }}
            />
          </div>
          <div className="ls-asset">
            <h3>{tr('site.favicon')}</h3>
            <div className="ls-asset-preview ls-asset-preview--icon">
              <img src={site.icons['192'] ?? '/favicon.svg'} alt="" width={48} height={48} />
            </div>
            <p className="ls-field-hint">{tr('site.hint.favicon')}</p>
            <AssetStatus state={iconState} tr={tr} />
            <div className="ls-admin-actions">
              <button
                type="button"
                className="ls-button ls-button--secondary"
                onClick={() => iconInput.current?.click()}
              >
                {tr('site.upload')}
              </button>
              {site.icons['32'] && (
                <button
                  type="button"
                  className="ls-button ls-button--danger"
                  onClick={() => void remove('favicon')}
                >
                  {tr('site.useDefault')}
                </button>
              )}
            </div>
            <input
              ref={iconInput}
              type="file"
              hidden
              accept="image/png,image/webp"
              onChange={(e) => {
                const file = e.target.files?.[0];
                if (file) void upload('favicon', file);
                e.target.value = '';
              }}
            />
          </div>
        </div>
      </section>

      <section className="ls-card ls-settings-card">
        <h2>{tr('site.intro')}</h2>
        <p className="ls-field-hint">{tr('site.hint.intro')}</p>
        <div className="ls-tabs" role="tablist" aria-label={tr('site.intro')}>
          {LANGUAGES.map((l) => (
            <button
              key={l}
              type="button"
              role="tab"
              aria-selected={introLang === l}
              className="ls-tab"
              onClick={() => setIntroLang(l)}
            >
              {tr(`site.language.${l}` as MessageKey)}
            </button>
          ))}
        </div>
        <div className="ls-settings-grid" role="tabpanel">
          <label className="ls-field">
            <span className="ls-field-label">{tr('site.intro.heading')}</span>
            <input
              value={intro.heading ?? ''}
              maxLength={160}
              onChange={(e) => setIntro({ heading: e.target.value })}
            />
          </label>
          <label className="ls-field">
            <span className="ls-field-label">{tr('site.intro.label')}</span>
            <input
              value={intro.label ?? ''}
              maxLength={60}
              onChange={(e) => setIntro({ label: e.target.value })}
            />
          </label>
          <label className="ls-field ls-settings-wide">
            <span className="ls-field-label">{tr('site.intro.text')}</span>
            <textarea
              value={intro.text ?? ''}
              rows={4}
              maxLength={2000}
              onChange={(e) => setIntro({ text: e.target.value })}
            />
            <span className="ls-field-hint">{tr('site.hint.introText')}</span>
          </label>
        </div>
      </section>

      <section className="ls-card ls-settings-card">
        <h2>{tr('site.headerLinks')}</h2>
        {linkList('site.header_links')}
        <h2>{tr('site.footerLinks')}</h2>
        {linkList('site.footer_links')}
      </section>

      <section className="ls-card ls-settings-card">
        <h2>{tr('site.legal')}</h2>
        <p className="ls-field-hint">{tr('site.hint.legal')}</p>
        <div className="ls-settings-grid">
          <label className="ls-field">
            <span className="ls-field-label">{tr('site.label.legal_notice_url')}</span>
            <input
              value={values['site.legal_notice_url']}
              inputMode="url"
              placeholder="https://"
              onChange={(e) => set('site.legal_notice_url', e.target.value)}
            />
            {pagePicker(values['site.legal_notice_url'], tr('site.legalNoticePage'), (page) =>
              set('site.legal_notice_url', `/p/${page.slug}`),
            )}
          </label>
          <label className="ls-field">
            <span className="ls-field-label">{tr('site.label.privacy_url')}</span>
            <input
              value={values['site.privacy_url']}
              inputMode="url"
              placeholder="https://"
              onChange={(e) => set('site.privacy_url', e.target.value)}
            />
            {pagePicker(values['site.privacy_url'], tr('site.privacyPage'), (page) =>
              set('site.privacy_url', `/p/${page.slug}`),
            )}
          </label>
        </div>
      </section>

      <section className="ls-card ls-settings-card">
        <h2>{tr('site.photos')}</h2>
        <label className="ls-check">
          <input
            type="checkbox"
            checked={values['media.hdr_delivery']}
            onChange={(e) => set('media.hdr_delivery', e.target.checked)}
          />
          <span>{tr('site.label.media.hdr_delivery')}</span>
        </label>
        <p className="ls-field-hint">{tr('site.hint.hdr')}</p>
      </section>

      <StatusLine status={status} />
      <div className="ls-settings-actions">
        <span className="ls-settings-dirty" aria-live="polite">
          {dirty ? tr('settings.unsaved') : ''}
        </span>
        <button type="submit" className="ls-button ls-button--primary" disabled={busy || !dirty}>
          {busy ? tr('settings.saving') : tr('settings.save')}
        </button>
      </div>
    </form>
  );
}

function AssetStatus({ state, tr }: { state?: Asset; tr: (key: MessageKey) => string }) {
  if (!state || state.status === 'ready') return null;
  if (state.status === 'processing')
    return (
      <p className="ls-field-hint" role="status">
        {tr('site.processing')}
      </p>
    );
  return (
    <p className="ls-form-error" role="alert">
      {tr('site.uploadFailed')} {state.error}
    </p>
  );
}
