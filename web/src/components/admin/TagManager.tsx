// Tags in the admin area: whether camera and lens tags are made, and every
// tag with its photos, to rename, merge into another of the same kind, or
// delete. Camera and lens tags are marked as automatic.
import { useState } from 'react';

import { browserApi, csrfHeader, saveSetting } from '../../api/browser';
import type { components } from '../../api/schema';
import { t, type Language, type MessageKey } from '../../i18n';
import { StatusLine, type Status } from './StatusLine';

type Tag = components['schemas']['ManagedTag'];

interface Props {
  lang: Language;
  tags: Tag[];
  automatic: boolean;
}

export function TagManager({ lang, tags: initial, automatic: initialAutomatic }: Props) {
  const tr = (key: MessageKey, values?: Record<string, string>) => t(lang, key, values);
  const [tags, setTags] = useState(initial);
  const [automatic, setAutomatic] = useState(initialAutomatic);
  const [editing, setEditing] = useState<string>();
  const [name, setName] = useState('');
  const [mergeInto, setMergeInto] = useState<Record<string, string>>({});
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<Status>();

  const fail = (message?: string) =>
    setStatus({ kind: 'error', text: `${tr('settings.failed')} ${message ?? ''}`.trim() });

  async function toggleAutomatic(on: boolean) {
    setBusy(true);
    const error = await saveSetting('tags.automatic', on);
    setBusy(false);
    if (error !== undefined) return fail(error);
    setAutomatic(on);
    setStatus({ kind: 'ok', text: tr('site.saved') });
  }

  async function rename(tag: Tag) {
    setBusy(true);
    const { data, error } = await browserApi()
      .PATCH('/api/v1/admin/tags/{slug}', {
        params: { path: { slug: tag.slug }, header: await csrfHeader() },
        body: { name },
      })
      .catch(() => ({ data: undefined, error: undefined }));
    setBusy(false);
    if (!data) return fail(error?.message);
    setTags((list) => list.map((t) => (t.slug === tag.slug ? data : t)));
    setEditing(undefined);
    setStatus({ kind: 'ok', text: tr('tags.renamed') });
  }

  async function merge(tag: Tag) {
    const into = tags.find((t) => t.slug === mergeInto[tag.slug]);
    if (!into) return;
    if (!window.confirm(tr('tags.mergeConfirm', { from: tag.name, into: into.name }))) return;
    setBusy(true);
    const { data, error } = await browserApi()
      .POST('/api/v1/admin/tags/{slug}/merge', {
        params: { path: { slug: tag.slug }, header: await csrfHeader() },
        body: { into: into.slug },
      })
      .catch(() => ({ data: undefined, error: undefined }));
    setBusy(false);
    if (!data) return fail(error?.message);
    setTags((list) =>
      list.filter((t) => t.slug !== tag.slug).map((t) => (t.slug === data.slug ? data : t)),
    );
    setStatus({ kind: 'ok', text: tr('tags.merged', { into: data.name }) });
  }

  async function remove(tag: Tag) {
    if (!window.confirm(tr('tags.deleteConfirm', { name: tag.name, count: String(tag.photos) })))
      return;
    setBusy(true);
    const { response } = await browserApi()
      .DELETE('/api/v1/admin/tags/{slug}', {
        params: { path: { slug: tag.slug }, header: await csrfHeader() },
      })
      .catch(() => ({ response: undefined }));
    setBusy(false);
    if (!response?.ok) return fail();
    setTags((list) => list.filter((t) => t.slug !== tag.slug));
    setStatus({ kind: 'ok', text: tr('tags.deleted', { name: tag.name }) });
  }

  return (
    <div className="ls-settings">
      <section className="ls-card ls-settings-card">
        <h2>{tr('tags.automatic.title')}</h2>
        <label className="ls-check">
          <input
            type="checkbox"
            checked={automatic}
            disabled={busy}
            onChange={(e) => void toggleAutomatic(e.target.checked)}
          />
          <span>
            {tr('tags.automatic.label')}
            <small className="ls-field-hint">{tr('tags.automatic.hint')}</small>
          </span>
        </label>
      </section>
      <StatusLine status={status} />
      {tags.length === 0 ? (
        <p className="ls-admin-lead">{tr('tags.empty')}</p>
      ) : (
        <table className="ls-table ls-tag-table">
          <thead>
            <tr>
              <th>{tr('tags.name')}</th>
              <th>{tr('tags.photos')}</th>
              <th>{tr('tags.actions')}</th>
            </tr>
          </thead>
          <tbody>
            {tags.map((tag) => {
              const others = tags.filter((t) => t.kind === tag.kind && t.slug !== tag.slug);
              return (
                <tr key={tag.slug}>
                  <td>
                    {editing === tag.slug ? (
                      <form
                        className="ls-tag-add"
                        onSubmit={(e) => {
                          e.preventDefault();
                          void rename(tag);
                        }}
                      >
                        <input
                          value={name}
                          maxLength={100}
                          aria-label={tr('tags.name')}
                          autoFocus
                          onChange={(e) => setName(e.target.value)}
                        />
                        <button
                          type="submit"
                          className="ls-button ls-button--primary"
                          disabled={busy}
                        >
                          {tr('settings.save')}
                        </button>
                        <button
                          type="button"
                          className="ls-link-button"
                          onClick={() => setEditing(undefined)}
                        >
                          {tr('tags.cancel')}
                        </button>
                      </form>
                    ) : (
                      <span className="ls-check">
                        <span>
                          <a href={`/t/${tag.slug}`}>{tag.name}</a>
                          {tag.kind !== 'manual' && (
                            <small className="ls-field-hint">
                              {tr('tags.automaticKind', {
                                kind: tr(`tags.kind.${tag.kind}` as MessageKey),
                              })}
                            </small>
                          )}
                        </span>
                      </span>
                    )}
                  </td>
                  <td>{tag.photos}</td>
                  <td>
                    <div className="ls-tag-actions">
                      <button
                        type="button"
                        className="ls-button ls-button--secondary"
                        disabled={busy}
                        onClick={() => {
                          setEditing(tag.slug);
                          setName(tag.name);
                        }}
                      >
                        {tr('tags.rename')}
                      </button>
                      {others.length > 0 && (
                        <>
                          <select
                            aria-label={tr('tags.mergeInto', { name: tag.name })}
                            value={mergeInto[tag.slug] ?? ''}
                            onChange={(e) =>
                              setMergeInto((m) => ({ ...m, [tag.slug]: e.target.value }))
                            }
                          >
                            <option value="">{tr('tags.mergeChoose')}</option>
                            {others.map((o) => (
                              <option key={o.slug} value={o.slug}>
                                {o.name}
                              </option>
                            ))}
                          </select>
                          <button
                            type="button"
                            className="ls-button ls-button--secondary"
                            disabled={busy || !mergeInto[tag.slug]}
                            onClick={() => void merge(tag)}
                          >
                            {tr('tags.merge')}
                          </button>
                        </>
                      )}
                      <button
                        type="button"
                        className="ls-link-button ls-link-button--danger"
                        disabled={busy}
                        onClick={() => void remove(tag)}
                      >
                        {tr('tags.delete')}
                      </button>
                    </div>
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      )}
    </div>
  );
}
