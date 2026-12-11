// Settings → Categories: create, rename, describe, order and delete the
// categories that group photos across albums. Each has a name (and an
// optional description) per UI language; albums choose a default category in
// their settings, photos their own in the album's photo list.
import { useState, type SubmitEvent } from 'react';

import { browserApi, csrfHeader } from '../../api/browser';
import type { components } from '../../api/schema';
import { messages, t, type Language, type MessageKey } from '../../i18n';
import { categoryName } from '../../lib/categories';
import { StatusLine, type Status } from './StatusLine';

type Category = components['schemas']['ManagedCategory'];

interface Props {
  lang: Language;
  categories: Category[];
}

interface Draft {
  slug: string;
  names: Record<string, string>;
  descriptions: Record<string, string>;
  /** A photo's page link or short ID; empty for the newest public photo. */
  cover: string;
}

/** The UI languages: a name and description each. */
const LANGUAGES = Object.keys(messages) as Language[];

const empty = (): Draft => ({ slug: '', names: {}, descriptions: {}, cover: '' });

/** The short ID from a photo page link (`/a/{album}/{id}`) or the ID itself. */
function photoId(input: string): string {
  const parts = input.trim().split(/[/?#]/).filter(Boolean);
  return parts.find((p) => /^[0-9A-Za-z]{10}$/.test(p)) ?? input.trim();
}

export function CategoryManager({ lang, categories: initial }: Props) {
  const tr = (k: MessageKey, values?: Record<string, string>) => t(lang, k, values);
  const [categories, setCategories] = useState(initial);
  const [editing, setEditing] = useState<string | null>(null);
  const [draft, setDraft] = useState<Draft>(empty);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<Status>();

  const fail = (message?: string) =>
    setStatus({ kind: 'error', text: message || tr('settings.failed') });

  function edit(category: Category | null) {
    setStatus(undefined);
    setEditing(category ? category.slug : '');
    setDraft(
      category
        ? {
            slug: category.slug,
            names: { ...category.names },
            descriptions: { ...category.descriptions },
            cover: category.cover ?? '',
          }
        : empty(),
    );
  }

  async function save(event: SubmitEvent) {
    event.preventDefault();
    if (editing === null) return;
    setBusy(true);
    setStatus(undefined);
    const header = await csrfHeader();
    const api = browserApi();
    const result =
      editing === ''
        ? await api
            .POST('/api/v1/admin/categories', {
              params: { header },
              body: {
                names: draft.names,
                descriptions: draft.descriptions,
                slug: draft.slug.trim() || null,
              },
            })
            .catch(() => ({ data: undefined, error: undefined }))
        : await api
            .PATCH('/api/v1/admin/categories/{slug}', {
              params: { path: { slug: editing }, header },
              body: {
                names: draft.names,
                descriptions: draft.descriptions,
                slug: draft.slug.trim() || null,
                cover: draft.cover.trim() ? photoId(draft.cover) : null,
              },
            })
            .catch(() => ({ data: undefined, error: undefined }));
    setBusy(false);
    if (!result.data) {
      fail(result.error?.message);
      return;
    }
    const saved = result.data;
    setCategories((list) =>
      editing === '' ? [...list, saved] : list.map((c) => (c.slug === editing ? saved : c)),
    );
    setEditing(null);
    setStatus({
      kind: 'ok',
      text: tr('categories.saved', { name: categoryName(saved.names, lang) }),
    });
  }

  async function remove(category: Category) {
    const name = categoryName(category.names, lang);
    if (!window.confirm(tr('categories.deleteConfirm', { name }))) return;
    setBusy(true);
    const { response } = await browserApi()
      .DELETE('/api/v1/admin/categories/{slug}', {
        params: { path: { slug: category.slug }, header: await csrfHeader() },
      })
      .catch(() => ({ response: undefined }));
    setBusy(false);
    if (!response?.ok) {
      fail();
      return;
    }
    setCategories((list) => list.filter((c) => c.slug !== category.slug));
    setStatus({ kind: 'ok', text: tr('categories.deleted', { name }) });
  }

  async function move(index: number, by: number) {
    const order = categories.map((c) => c.slug);
    const [moved] = order.splice(index, 1);
    order.splice(index + by, 0, moved);
    setBusy(true);
    const { data, error } = await browserApi()
      .PUT('/api/v1/admin/categories/order', {
        params: { header: await csrfHeader() },
        body: { slugs: order },
      })
      .catch(() => ({ data: undefined, error: undefined }));
    setBusy(false);
    if (!data) {
      fail(error?.message);
      return;
    }
    setCategories(data);
  }

  const setText = (field: 'names' | 'descriptions', language: string, value: string) =>
    setDraft((d) => ({ ...d, [field]: { ...d[field], [language]: value } }));

  return (
    <>
      <div className="ls-admin-actions">
        <button
          type="button"
          className="ls-button ls-button--primary"
          disabled={busy}
          onClick={() => edit(null)}
        >
          {tr('categories.new')}
        </button>
      </div>
      <StatusLine status={status} />

      {editing !== null && (
        <form className="ls-card ls-settings-card ls-form" onSubmit={(e) => void save(e)}>
          <h2>{editing === '' ? tr('categories.new') : tr('categories.edit')}</h2>
          {LANGUAGES.map((language) => (
            <div key={language}>
              <label className="ls-field">
                <span className="ls-field-label">
                  {tr('categories.name', {
                    language: tr(`site.language.${language}` as MessageKey),
                  })}
                </span>
                <input
                  value={draft.names[language] ?? ''}
                  maxLength={60}
                  onChange={(e) => setText('names', language, e.target.value)}
                />
              </label>
              <label className="ls-field">
                <span className="ls-field-label">
                  {tr('categories.description', {
                    language: tr(`site.language.${language}` as MessageKey),
                  })}
                </span>
                <textarea
                  rows={2}
                  maxLength={2000}
                  value={draft.descriptions[language] ?? ''}
                  onChange={(e) => setText('descriptions', language, e.target.value)}
                />
              </label>
            </div>
          ))}
          <label className="ls-field">
            <span className="ls-field-label">{tr('categories.slug')}</span>
            <input
              value={draft.slug}
              maxLength={80}
              placeholder={tr('categories.slugAuto')}
              onChange={(e) => setDraft((d) => ({ ...d, slug: e.target.value }))}
            />
            <span className="ls-field-hint">{tr('categories.slugHint')}</span>
          </label>
          {editing !== '' && (
            <label className="ls-field">
              <span className="ls-field-label">{tr('categories.cover')}</span>
              <input
                value={draft.cover}
                placeholder={tr('categories.coverAuto')}
                onChange={(e) => setDraft((d) => ({ ...d, cover: e.target.value }))}
              />
              <span className="ls-field-hint">{tr('categories.coverHint')}</span>
            </label>
          )}
          <div className="ls-admin-actions">
            <button type="submit" className="ls-button ls-button--primary" disabled={busy}>
              {tr('categories.save')}
            </button>
            <button
              type="button"
              className="ls-button ls-button--secondary"
              onClick={() => setEditing(null)}
            >
              {tr('categories.cancel')}
            </button>
          </div>
        </form>
      )}

      {categories.length === 0 ? (
        <p className="ls-admin-lead">{tr('categories.nothing')}</p>
      ) : (
        <table className="ls-table">
          <thead>
            <tr>
              <th>{tr('categories.column.name')}</th>
              <th>{tr('categories.column.page')}</th>
              <th>{tr('categories.column.photos')}</th>
              <th>
                <span className="ls-visually-hidden">{tr('categories.column.actions')}</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {categories.map((c, index) => (
              <tr key={c.slug}>
                <td>{categoryName(c.names, lang)}</td>
                <td>
                  <a href={`/c/${c.slug}`}>
                    <code>/c/{c.slug}</code>
                  </a>
                </td>
                <td>{c.photos}</td>
                <td>
                  <span className="ls-admin-actions">
                    <button
                      type="button"
                      className="ls-button ls-button--secondary"
                      disabled={busy || index === 0}
                      aria-label={tr('categories.up', { name: categoryName(c.names, lang) })}
                      onClick={() => void move(index, -1)}
                    >
                      ↑
                    </button>
                    <button
                      type="button"
                      className="ls-button ls-button--secondary"
                      disabled={busy || index === categories.length - 1}
                      aria-label={tr('categories.down', { name: categoryName(c.names, lang) })}
                      onClick={() => void move(index, 1)}
                    >
                      ↓
                    </button>
                    <button
                      type="button"
                      className="ls-button ls-button--secondary"
                      disabled={busy}
                      onClick={() => edit(c)}
                    >
                      {tr('categories.edit')}
                    </button>
                    <button
                      type="button"
                      className="ls-button ls-button--danger"
                      disabled={busy}
                      onClick={() => void remove(c)}
                    >
                      {tr('categories.delete')}
                    </button>
                  </span>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </>
  );
}
