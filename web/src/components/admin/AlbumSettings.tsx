// Album settings: visibility first, because it decides who sees the album,
// then content and order. Unsaved changes survive switching tabs and
// reloading (session storage), and leaving with unsaved changes asks first.
import { useEffect, useMemo, useState, type FormEvent } from 'react';

import type { Level } from '../../admin/albums';
import { browserApi, csrfHeader } from '../../api/browser';
import { t, type Language, type MessageKey } from '../../i18n';

export interface SettingsValues {
  title: string;
  description: string;
  slug: string;
  parent: string;
  eventDate: string;
  timeZone: string;
  sortOrder: 'capture_asc' | 'capture_desc' | 'manual';
  cover: string;
  visibility: Level;
}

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
  origin: string;
  parents: Option[];
  photos: Option[];
  /** What goes to the trash with the album. */
  contents: { photos: number; albums: number };
}

const LEVELS: Level[] = ['public', 'unlisted', 'private'];
const RANK: Record<Level, number> = { public: 0, unlisted: 1, private: 2 };

export function AlbumSettings({
  album,
  lang,
  initial,
  effective,
  linkSecret: initialSecret,
  origin,
  parents,
  photos,
  contents,
}: Props) {
  const tr = (key: MessageKey, values?: Record<string, string>) => t(lang, key, values);
  const storageKey = `ls-album-settings-${album}`;
  const [saved, setSaved] = useState(initial);
  // Changes kept from an earlier visit in this tab, if the album hasn't
  // changed elsewhere since. Rendered in the browser only (client:only).
  const [values, setValues] = useState<SettingsValues>(() => {
    try {
      const stored = sessionStorage.getItem(storageKey);
      if (stored) {
        const draft = JSON.parse(stored) as { base: SettingsValues; values: SettingsValues };
        if (JSON.stringify(draft.base) === JSON.stringify(initial)) return draft.values;
      }
    } catch {
      // Unreadable draft: start from the saved values.
    }
    return initial;
  });
  const [secret, setSecret] = useState(initialSecret);
  const [status, setStatus] = useState<{ kind: 'ok' | 'error'; text: string }>();
  const [busy, setBusy] = useState(false);
  const [copied, setCopied] = useState(false);

  const dirty = useMemo(() => JSON.stringify(values) !== JSON.stringify(saved), [values, saved]);

  useEffect(() => {
    if (dirty) sessionStorage.setItem(storageKey, JSON.stringify({ base: saved, values }));
    else sessionStorage.removeItem(storageKey);
  }, [dirty, saved, storageKey, values]);

  useEffect(() => {
    if (!dirty) return;
    const onLeave = (event: BeforeUnloadEvent) => {
      event.preventDefault();
      event.returnValue = '';
    };
    window.addEventListener('beforeunload', onLeave);
    return () => window.removeEventListener('beforeunload', onLeave);
  }, [dirty]);

  const set = <K extends keyof SettingsValues>(key: K, value: SettingsValues[K]) =>
    setValues((v) => ({ ...v, [key]: value }));

  // The parent's level applies when it is stricter. `effective` describes
  // the path as loaded; after a move it is unknown until the page reloads.
  const samePath = values.parent === initial.parent && saved.parent === initial.parent;
  const inherited = samePath && RANK[effective] > RANK[values.visibility] ? effective : null;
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
      if (values.slug !== saved.slug) changes.slug = values.slug.trim();
      if (values.eventDate !== saved.eventDate) changes.event_date = values.eventDate || null;
      if (values.timeZone !== saved.timeZone) changes.time_zone = values.timeZone || null;
      if (values.sortOrder !== saved.sortOrder) changes.sort_order = values.sortOrder;
      if (values.cover !== saved.cover) changes.cover = values.cover || null;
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
      sessionStorage.removeItem(storageKey);
      setSaved(values);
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
    if (!link) return;
    try {
      await navigator.clipboard.writeText(link);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 2500);
    } catch {
      window.prompt(tr('settings.copyLink'), link);
    }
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

  async function trash() {
    const message =
      contents.photos + contents.albums === 0
        ? tr('settings.trashConfirmEmpty', { title: saved.title })
        : tr('settings.trashConfirm', {
            title: saved.title,
            photos: String(contents.photos),
            albums: String(contents.albums),
          });
    if (!window.confirm(message)) return;
    const { response } = await browserApi()
      .DELETE('/api/v1/albums/{id}', {
        params: { path: { id: album }, header: await csrfHeader() },
      })
      .catch(() => ({ response: undefined }));
    if (response?.ok) {
      sessionStorage.removeItem(storageKey);
      setSaved(values);
      window.location.assign('/admin/albums');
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
        </div>
      </section>

      <p
        className={status?.kind === 'error' ? 'ls-form-error' : 'ls-settings-status'}
        role="status"
      >
        {status?.text}
      </p>
      <div className="ls-settings-actions">
        <button type="button" className="ls-button ls-button--danger" onClick={() => void trash()}>
          {tr('settings.trash')}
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
