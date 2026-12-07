// Album settings: visibility first, because it decides who sees the album,
// then content and order, then which metadata visitors see. Unsaved changes survive switching tabs and
// reloading (session storage), and leaving with unsaved changes asks first.
import { useMemo, useState, type FormEvent } from 'react';

import type { Level } from '../../admin/albums';
import { useDraft } from '../../admin/draft';
import { FIELDS, type Field } from '../../admin/metadata';
import { browserApi, csrfHeader } from '../../api/browser';
import type { components } from '../../api/schema';
import { t, type Language, type MessageKey } from '../../i18n';
import { FieldChoices } from './MetadataChoices';
import { StatusLine, type Status } from './StatusLine';
import { useCopy } from '../ui/useCopy';

export interface SettingsValues {
  title: string;
  description: string;
  /** Call-to-action button; shown when both are set. */
  buttonLabel: string;
  buttonUrl: string;
  /** Texts for search results and link previews; empty: title and description. */
  seoTitle: string;
  seoDescription: string;
  slug: string;
  parent: string;
  eventDate: string;
  timeZone: string;
  /** Empty: the site's default. */
  sortOrder: '' | 'capture_asc' | 'capture_desc' | 'manual';
  cover: string;
  visibility: Level;
  /** Slug of the default category; empty for none. */
  category: string;
  /** The album chooses its own metadata; otherwise it shows `inherited`. */
  metadataOwn: boolean;
  metadata: Field[];
  /** `default`, `allow` or `deny`. */
  searchEngines: 'default' | 'allow' | 'deny';
  /** Empty: the site's default. */
  downloads: '' | 'off' | 'web' | 'full';
  /** Whether the album's archive includes its videos. */
  archiveVideos: 'default' | 'yes' | 'no';
  /** Whether visitors see each counter. */
  showViews: Choice;
  showDownloads: Choice;
  showShares: Choice;
}

/** An album's own yes or no, or the site's default. */
type Choice = 'default' | 'yes' | 'no';

const COUNTERS = [
  ['showViews', 'show_views', 'views'],
  ['showDownloads', 'show_downloads', 'downloads'],
  ['showShares', 'show_shares', 'shares'],
] as const;

/** One-line texts sent as they are; empty removes them. */
const TEXTS = [
  ['buttonLabel', 'button_label'],
  ['buttonUrl', 'button_url'],
  ['seoTitle', 'seo_title'],
  ['seoDescription', 'seo_description'],
] as const;

interface Option {
  id: string;
  label: string;
}

interface Props {
  album: string;
  lang: Language;
  initial: SettingsValues;
  /** The level that applies, from the album path. */
  effective: Level;
  linkSecret: string | null;
  /** `LEAFSHUTTER_PUBLIC_URL`, if set. Otherwise links use the address in
   * the browser: behind a reverse proxy, the web app itself only sees its
   * internal address. */
  publicUrl: string | null;
  parents: Option[];
  photos: Option[];
  /** Categories to choose the default from: slug and name. */
  categories: Option[];
  /** What goes to the trash with the album. */
  contents: { photos: number; albums: number };
  /** The metadata the album shows without its own choice. */
  inheritedMetadata: Field[];
  /** The site's defaults, which apply where the album doesn't choose. */
  defaults: components['schemas']['AlbumDefaults'];
}

const LEVELS: Level[] = ['public', 'unlisted', 'private'];
const RANK: Record<Level, number> = { public: 0, unlisted: 1, private: 2 };

export function AlbumSettings({
  album,
  lang,
  initial,
  effective,
  linkSecret: initialSecret,
  publicUrl,
  parents,
  photos,
  categories,
  defaults,
  contents,
  inheritedMetadata,
}: Props) {
  const tr = (key: MessageKey, values?: Record<string, string>) => t(lang, key, values);
  // Changes kept from an earlier visit in this tab, if the album hasn't
  // changed elsewhere since. Rendered in the browser only (client:only).
  const { values, setValues, saved, dirty, commit } = useDraft(
    `ls-album-settings-${album}`,
    initial,
  );
  const [secret, setSecret] = useState(initialSecret);
  const [status, setStatus] = useState<Status>();
  const [busy, setBusy] = useState(false);
  // Deleting the album keeps its photos, without an album, when checked.
  const [keepMedia, setKeepMedia] = useState(false);
  const [copied, copy] = useCopy();

  const set = <K extends keyof SettingsValues>(key: K, value: SettingsValues[K]) =>
    setValues((v) => ({ ...v, [key]: value }));

  // The parent's level applies when it is stricter. `effective` describes
  // the path as loaded; after a move it is unknown until the page reloads.
  const samePath = values.parent === initial.parent && saved.parent === initial.parent;
  const inherited = samePath && RANK[effective] > RANK[values.visibility] ? effective : null;
  const origin = (publicUrl ?? window.location.origin).replace(/\/+$/, '');
  const link = secret ? `${origin}/a/${saved.slug}~${secret}` : null;

  async function save(event: FormEvent) {
    event.preventDefault();
    if (!values.title.trim()) {
      setStatus({ kind: 'error', text: tr('admin.newAlbum.titleRequired') });
      return;
    }
    setBusy(true);
    setStatus(undefined);
    const header = await csrfHeader();
    const api = browserApi();
    try {
      const changes: Record<string, unknown> = {};
      if (values.title !== saved.title) changes.title = values.title.trim();
      if (values.description !== saved.description) changes.description = values.description;
      for (const [key, field] of TEXTS) {
        if (values[key] !== saved[key]) changes[field] = values[key].trim();
      }
      if (values.slug !== saved.slug) changes.slug = values.slug.trim();
      if (values.eventDate !== saved.eventDate) changes.event_date = values.eventDate || null;
      if (values.timeZone !== saved.timeZone) changes.time_zone = values.timeZone || null;
      if (values.sortOrder !== saved.sortOrder) changes.sort_order = values.sortOrder || null;
      if (values.cover !== saved.cover) changes.cover = values.cover || null;
      if (values.category !== saved.category) changes.default_category = values.category || null;
      if (values.downloads !== saved.downloads) changes.downloads = values.downloads || null;
      if (values.archiveVideos !== saved.archiveVideos) {
        changes.archive_videos =
          values.archiveVideos === 'default' ? null : values.archiveVideos === 'yes';
      }
      for (const [key, field] of COUNTERS) {
        if (values[key] !== saved[key]) {
          changes[field] = values[key] === 'default' ? null : values[key] === 'yes';
        }
      }
      if (values.searchEngines !== saved.searchEngines) {
        changes.search_engines =
          values.searchEngines === 'default' ? null : values.searchEngines === 'allow';
      }
      if (
        values.metadataOwn !== saved.metadataOwn ||
        (values.metadataOwn && values.metadata.join() !== saved.metadata.join())
      ) {
        changes.metadata_shown = values.metadataOwn ? values.metadata : null;
      }
      if (Object.keys(changes).length > 0) {
        const { error } = await api.PATCH('/api/v1/albums/{id}', {
          params: { path: { id: album }, header },
          body: changes as never,
        });
        if (error) throw new Error(error.message);
      }
      if (values.parent !== saved.parent) {
        const { error } = await api.POST('/api/v1/albums/{id}/move', {
          params: { path: { id: album }, header },
          body: { parent: values.parent || null },
        });
        if (error) throw new Error(error.message);
      }
      if (values.visibility !== saved.visibility) {
        const { data, error } = await api.PUT('/api/v1/albums/{id}/visibility', {
          params: { path: { id: album }, header },
          body: { visibility: values.visibility },
        });
        if (error) throw new Error(error.message);
        setSecret(data.link_secret ?? null);
      }
      commit();
      setStatus({ kind: 'ok', text: tr('settings.saved') });
      // Effective level, breadcrumbs and links follow from the server.
      window.setTimeout(() => window.location.reload(), 600);
    } catch (error) {
      setStatus({
        kind: 'error',
        text: `${tr('settings.failed')} ${(error as Error).message ?? ''}`.trim(),
      });
    }
    setBusy(false);
  }

  async function copyLink() {
    if (link) await copy(link, tr('settings.copyLink'));
  }

  async function renewLink() {
    if (!window.confirm(tr('settings.renewConfirm'))) return;
    const { data } = await browserApi()
      .POST('/api/v1/albums/{id}/link', {
        params: { path: { id: album }, header: await csrfHeader() },
      })
      .catch(() => ({ data: undefined }));
    if (data) {
      setSecret(data.link_secret);
      setStatus({ kind: 'ok', text: tr('settings.renewed') });
    } else {
      setStatus({ kind: 'error', text: tr('settings.failed') });
    }
  }

  async function trash(permanently = false) {
    const counts = {
      title: saved.title,
      photos: String(contents.photos),
      albums: String(contents.albums),
    };
    const keep = keepMedia && contents.photos > 0;
    const message = keep
      ? tr(permanently ? 'settings.deleteConfirmKeep' : 'settings.trashConfirmKeep', counts)
      : permanently
        ? tr('settings.deleteConfirm', counts)
        : contents.photos === 0 && contents.albums === 0
          ? tr('settings.trashConfirmEmpty', { title: saved.title })
          : tr('settings.trashConfirm', counts);
    if (!window.confirm(message)) return;
    const { response } = await browserApi()
      .DELETE('/api/v1/albums/{id}', {
        params: {
          path: { id: album },
          query: {
            ...(permanently ? { permanently: true } : {}),
            ...(keep ? { keep_media: true } : {}),
          },
          header: await csrfHeader(),
        },
      })
      .catch(() => ({ response: undefined }));
    if (response?.ok) {
      commit();
      window.location.assign('/settings/albums');
    } else {
      setStatus({ kind: 'error', text: tr('settings.failed') });
    }
  }

  const zones = useMemo(() => {
    try {
      return Intl.supportedValuesOf('timeZone');
    } catch {
      return [];
    }
  }, []);

  return (
    <form className="ls-settings" onSubmit={(e) => void save(e)} noValidate>
      <section className="ls-card ls-settings-card">
        <h2>{tr('settings.visibility')}</h2>
        <div className="ls-level-choices" role="radiogroup" aria-label={tr('settings.visibility')}>
          {LEVELS.map((level) => (
            <label key={level} className="ls-level-choice">
              <input
                type="radio"
                name="visibility"
                value={level}
                checked={values.visibility === level}
                onChange={() => set('visibility', level)}
              />
              <span>
                <strong>{tr(`level.${level}`)}</strong>
                <span>{tr(`settings.level.${level}`)}</span>
              </span>
            </label>
          ))}
        </div>
        {values.visibility === 'unlisted' && saved.visibility === 'unlisted' && link && (
          <div className="ls-link-box">
            <code>{link}</code>
            <button
              type="button"
              className="ls-button ls-button--secondary"
              onClick={() => void copyLink()}
            >
              {copied ? tr('share.copied') : tr('settings.copyLink')}
            </button>
            <button
              type="button"
              className="ls-button ls-button--secondary"
              onClick={() => void renewLink()}
            >
              {tr('settings.renewLink')}
            </button>
          </div>
        )}
        {values.visibility === 'unlisted' && saved.visibility !== 'unlisted' && (
          <p className="ls-field-hint">{tr('settings.linkAfterSave')}</p>
        )}
        {inherited && (
          <p className="ls-settings-note" role="note">
            {tr('settings.inherited', { level: tr(`level.${inherited}`) })}
          </p>
        )}
        {RANK[values.visibility] > RANK[saved.visibility] && (
          <p className="ls-field-hint">{tr('settings.stricter')}</p>
        )}
      </section>

      <section className="ls-card ls-settings-card">
        <h2>{tr('settings.content')}</h2>
        <div className="ls-settings-grid">
          <label className="ls-field ls-settings-wide">
            <span className="ls-field-label">{tr('admin.newAlbum.titleLabel')}</span>
            <input
              value={values.title}
              maxLength={200}
              onChange={(e) => set('title', e.target.value)}
              required
            />
          </label>
          <label className="ls-field ls-settings-wide">
            <span className="ls-field-label">{tr('settings.description')}</span>
            <textarea
              value={values.description}
              onChange={(e) => set('description', e.target.value)}
              rows={4}
            />
          </label>
          <label className="ls-field">
            <span className="ls-field-label">{tr('settings.buttonLabel')}</span>
            <input
              value={values.buttonLabel}
              maxLength={60}
              onChange={(e) => set('buttonLabel', e.target.value)}
            />
          </label>
          <label className="ls-field">
            <span className="ls-field-label">{tr('settings.buttonUrl')}</span>
            <input
              type="url"
              inputMode="url"
              value={values.buttonUrl}
              maxLength={2000}
              autoCapitalize="none"
              spellCheck={false}
              placeholder="https://"
              onChange={(e) => set('buttonUrl', e.target.value)}
            />
          </label>
          <p className="ls-field-hint ls-settings-wide">{tr('settings.buttonHint')}</p>
          <label className="ls-field ls-settings-wide">
            <span className="ls-field-label">{tr('settings.seoTitle')}</span>
            <input
              value={values.seoTitle}
              maxLength={200}
              placeholder={values.title}
              onChange={(e) => set('seoTitle', e.target.value)}
            />
          </label>
          <label className="ls-field ls-settings-wide">
            <span className="ls-field-label">{tr('settings.seoDescription')}</span>
            <textarea
              value={values.seoDescription}
              maxLength={500}
              rows={2}
              onChange={(e) => set('seoDescription', e.target.value.replace(/\s*\n\s*/g, ' '))}
            />
            <span className="ls-field-hint">{tr('settings.seoHint')}</span>
          </label>
          <label className="ls-field">
            <span className="ls-field-label">{tr('settings.slug')}</span>
            <input
              value={values.slug}
              maxLength={80}
              autoCapitalize="none"
              spellCheck={false}
              onChange={(e) => set('slug', e.target.value.toLowerCase())}
            />
            {values.slug !== saved.slug && (
              <span className="ls-field-hint">
                {tr('settings.slugRedirect', { old: `/a/${saved.slug}` })}
              </span>
            )}
          </label>
          <label className="ls-field">
            <span className="ls-field-label">{tr('admin.newAlbum.parent')}</span>
            <select value={values.parent} onChange={(e) => set('parent', e.target.value)}>
              <option value="">{tr('admin.newAlbum.noParent')}</option>
              {parents.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.label}
                </option>
              ))}
            </select>
          </label>
          <label className="ls-field">
            <span className="ls-field-label">{tr('settings.eventDate')}</span>
            <input
              type="date"
              value={values.eventDate}
              onChange={(e) => set('eventDate', e.target.value)}
            />
          </label>
          <label className="ls-field">
            <span className="ls-field-label">{tr('settings.timeZone')}</span>
            <select value={values.timeZone} onChange={(e) => set('timeZone', e.target.value)}>
              <option value="">{tr('settings.timeZoneDefault')}</option>
              {zones.map((zone) => (
                <option key={zone} value={zone}>
                  {zone}
                </option>
              ))}
            </select>
          </label>
          <label className="ls-field">
            <span className="ls-field-label">{tr('settings.sortOrder')}</span>
            <select
              value={values.sortOrder}
              onChange={(e) => set('sortOrder', e.target.value as SettingsValues['sortOrder'])}
            >
              <option value="">
                {tr('settings.siteDefault', { value: tr(`settings.sort.${defaults.sort_order}`) })}
              </option>
              <option value="capture_asc">{tr('settings.sort.capture_asc')}</option>
              <option value="capture_desc">{tr('settings.sort.capture_desc')}</option>
              <option value="manual">{tr('settings.sort.manual')}</option>
            </select>
          </label>
          <label className="ls-field">
            <span className="ls-field-label">{tr('settings.cover')}</span>
            <select value={values.cover} onChange={(e) => set('cover', e.target.value)}>
              <option value="">{tr('settings.coverFirst')}</option>
              {photos.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.label}
                </option>
              ))}
            </select>
          </label>
          <label className="ls-field">
            <span className="ls-field-label">{tr('settings.category')}</span>
            <select value={values.category} onChange={(e) => set('category', e.target.value)}>
              <option value="">{tr('settings.categoryNone')}</option>
              {categories.map((c) => (
                <option key={c.id} value={c.id}>
                  {c.label}
                </option>
              ))}
            </select>
            <span className="ls-field-hint">{tr('settings.categoryHint')}</span>
          </label>
          <label className="ls-field">
            <span className="ls-field-label">{tr('settings.downloads')}</span>
            <select
              value={values.downloads}
              onChange={(e) => set('downloads', e.target.value as SettingsValues['downloads'])}
            >
              <option value="">
                {tr('settings.siteDefault', {
                  value: tr(`settings.downloads.${defaults.downloads}`),
                })}
              </option>
              <option value="off">{tr('settings.downloads.off')}</option>
              <option value="web">{tr('settings.downloads.web')}</option>
              <option value="full">{tr('settings.downloads.full')}</option>
            </select>
            <span className="ls-field-hint">{tr('settings.downloads.hint')}</span>
          </label>
          {(values.downloads || defaults.downloads) !== 'off' && (
            <label className="ls-field">
              <span className="ls-field-label">{tr('settings.archiveVideos')}</span>
              <select
                value={values.archiveVideos}
                onChange={(e) =>
                  set('archiveVideos', e.target.value as SettingsValues['archiveVideos'])
                }
              >
                <option value="default">
                  {tr('settings.siteDefault', {
                    value: tr(
                      defaults.archive_videos
                        ? 'settings.archiveVideos.yes'
                        : 'settings.archiveVideos.no',
                    ),
                  })}
                </option>
                <option value="yes">{tr('settings.archiveVideos.yes')}</option>
                <option value="no">{tr('settings.archiveVideos.no')}</option>
              </select>
              <span className="ls-field-hint">{tr('settings.archiveVideos.hint')}</span>
            </label>
          )}
          <label className="ls-field">
            <span className="ls-field-label">{tr('settings.searchEngines')}</span>
            <select
              value={values.searchEngines}
              onChange={(e) =>
                set('searchEngines', e.target.value as SettingsValues['searchEngines'])
              }
            >
              <option value="default">
                {tr('settings.siteDefault', {
                  value: tr(
                    defaults.search_engines
                      ? 'settings.searchEngines.allow'
                      : 'settings.searchEngines.deny',
                  ),
                })}
              </option>
              <option value="allow">{tr('settings.searchEngines.allow')}</option>
              <option value="deny">{tr('settings.searchEngines.deny')}</option>
            </select>
            <span className="ls-field-hint">{tr('settings.searchEngines.hint')}</span>
          </label>
        </div>
      </section>

      <section className="ls-card ls-settings-card">
        <h2>{tr('settings.counts')}</h2>
        <p className="ls-field-hint">{tr('settings.counts.hint')}</p>
        <div className="ls-settings-grid">
          {COUNTERS.map(([key, , counter]) => (
            <label key={key} className="ls-field">
              <span className="ls-field-label">{tr(`settings.counts.${counter}`)}</span>
              <select value={values[key]} onChange={(e) => set(key, e.target.value as Choice)}>
                <option value="default">
                  {tr('settings.siteDefault', {
                    value: tr(
                      defaults.counts[counter] ? 'settings.counts.yes' : 'settings.counts.no',
                    ),
                  })}
                </option>
                <option value="yes">{tr('settings.counts.yes')}</option>
                <option value="no">{tr('settings.counts.no')}</option>
              </select>
            </label>
          ))}
        </div>
      </section>

      <section className="ls-card ls-settings-card">
        <h2>{tr('settings.metadata')}</h2>
        <div className="ls-level-choices" role="radiogroup" aria-label={tr('settings.metadata')}>
          <label className="ls-level-choice">
            <input
              type="radio"
              name="metadata"
              checked={!values.metadataOwn}
              onChange={() => set('metadataOwn', false)}
            />
            <span>
              <strong>
                {tr(initial.parent ? 'settings.metadata.parent' : 'settings.metadata.site')}
              </strong>
              <span>
                {samePath
                  ? inheritedMetadata.length > 0
                    ? FIELDS.filter((f) => inheritedMetadata.includes(f))
                        .map((f) => tr(`metadata.field.${f}`))
                        .join(', ')
                    : tr('settings.metadata.nothing')
                  : tr('settings.metadata.afterMove')}
              </span>
            </span>
          </label>
          <label className="ls-level-choice">
            <input
              type="radio"
              name="metadata"
              checked={values.metadataOwn}
              onChange={() =>
                setValues((v) => ({
                  ...v,
                  metadataOwn: true,
                  // Start from what the album shows now.
                  metadata: v.metadataOwn ? v.metadata : inheritedMetadata,
                }))
              }
            />
            <span>
              <strong>{tr('settings.metadata.own')}</strong>
              <span>{tr('settings.metadata.ownHint')}</span>
            </span>
          </label>
        </div>
        {values.metadataOwn && (
          <FieldChoices
            lang={lang}
            label={tr('settings.metadata.label')}
            value={values.metadata}
            onChange={(v) => set('metadata', v)}
          />
        )}
        <p className="ls-field-hint">{tr('settings.metadata.hint')}</p>
      </section>

      <StatusLine status={status} />
      {contents.photos > 0 && (
        <label className="ls-check">
          <input
            type="checkbox"
            checked={keepMedia}
            onChange={(e) => setKeepMedia(e.target.checked)}
          />
          <span>
            {tr('settings.keepMedia', { photos: String(contents.photos) })}
            <small className="ls-field-hint">{tr('settings.keepMediaHint')}</small>
          </span>
        </label>
      )}
      <div className="ls-settings-actions">
        <button type="button" className="ls-button ls-button--danger" onClick={() => void trash()}>
          {tr('settings.trash')}
        </button>
        <button
          type="button"
          className="ls-link-button ls-link-button--danger"
          onClick={() => void trash(true)}
        >
          {tr('settings.delete')}
        </button>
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
