// Settings → Pages (#83): pages such as a legal notice, a privacy policy or
// an "About" page, at /p/{slug}. Each has a title and Markdown text per UI
// language. Header and footer links, the legal notice and the privacy
// policy choose them under Settings → Site.
import { useState, type SubmitEvent } from 'react';

import { browserApi, csrfHeader } from '../../api/browser';
import type { components } from '../../api/schema';
import { messages, t, type Language, type MessageKey } from '../../i18n';
import { inLanguage, renderMarkdown } from '../../lib/markdown';
import { StatusLine, type Status } from './StatusLine';

type Page = components['schemas']['Page'];

interface Props {
  lang: Language;
  pages: Page[];
}

interface Draft {
  slug: string;
  titles: Record<string, string>;
  bodies: Record<string, string>;
}

/** The UI languages: a title and text each. */
const LANGUAGES = Object.keys(messages) as Language[];

const empty = (): Draft => ({ slug: '', titles: {}, bodies: {} });

export function PageManager({ lang, pages: initial }: Props) {
  const tr = (k: MessageKey, values?: Record<string, string>) => t(lang, k, values);
  const [pages, setPages] = useState(initial);
  const [editing, setEditing] = useState<string | null>(null);
  const [draft, setDraft] = useState<Draft>(empty);
  const [preview, setPreview] = useState<Language | null>(null);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<Status>();

  const titleOf = (page: Page) => inLanguage(page.titles, lang, 'en');
  const fail = (message?: string) =>
    setStatus({ kind: 'error', text: message || tr('settings.failed') });

  function edit(page: Page | null) {
    setStatus(undefined);
    setPreview(null);
    setEditing(page ? page.slug : '');
    setDraft(
      page ? { slug: page.slug, titles: { ...page.titles }, bodies: { ...page.bodies } } : empty(),
    );
  }

  async function save(event: SubmitEvent) {
    event.preventDefault();
    if (editing === null) return;
    setBusy(true);
    setStatus(undefined);
    const header = await csrfHeader();
    const api = browserApi();
    const body = {
      titles: draft.titles,
      bodies: draft.bodies,
      slug: draft.slug.trim() || null,
    };
    const result =
      editing === ''
        ? await api
            .POST('/api/v1/admin/pages', { params: { header }, body })
            .catch(() => ({ data: undefined, error: undefined }))
        : await api
            .PATCH('/api/v1/admin/pages/{slug}', {
              params: { path: { slug: editing }, header },
              body,
            })
            .catch(() => ({ data: undefined, error: undefined }));
    setBusy(false);
    if (!result.data) {
      fail(result.error?.message);
      return;
    }
    const saved = result.data;
    setPages((list) =>
      (editing === '' ? [...list, saved] : list.map((p) => (p.slug === editing ? saved : p))).sort(
        (a, b) => a.slug.localeCompare(b.slug),
      ),
    );
    setEditing(null);
    setStatus({ kind: 'ok', text: tr('pages.saved', { name: titleOf(saved) }) });
  }

  async function remove(page: Page) {
    const name = titleOf(page);
    if (!window.confirm(tr('pages.deleteConfirm', { name }))) return;
    setBusy(true);
    const { response } = await browserApi()
      .DELETE('/api/v1/admin/pages/{slug}', {
        params: { path: { slug: page.slug }, header: await csrfHeader() },
      })
      .catch(() => ({ response: undefined }));
    setBusy(false);
    if (!response?.ok) {
      fail();
      return;
    }
    setPages((list) => list.filter((p) => p.slug !== page.slug));
    if (editing === page.slug) setEditing(null);
    setStatus({ kind: 'ok', text: tr('pages.deleted', { name }) });
  }

  const setText = (field: 'titles' | 'bodies', language: string, value: string) =>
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
          {tr('pages.new')}
        </button>
      </div>
      <StatusLine status={status} />

      {editing !== null && (
        <form className="ls-card ls-settings-card ls-form" onSubmit={(e) => void save(e)}>
          <h2>{editing === '' ? tr('pages.new') : tr('pages.edit')}</h2>
          {LANGUAGES.map((language) => {
            const name = tr(`site.language.${language}` as MessageKey);
            return (
              <fieldset key={language} className="ls-page-language">
                <legend>{name}</legend>
                <label className="ls-field">
                  <span className="ls-field-label">{tr('pages.title')}</span>
                  <input
                    value={draft.titles[language] ?? ''}
                    maxLength={120}
                    onChange={(e) => setText('titles', language, e.target.value)}
                  />
                </label>
                <label className="ls-field">
                  <span className="ls-field-label">{tr('pages.text')}</span>
                  <textarea
                    className="ls-code-input"
                    rows={12}
                    maxLength={100_000}
                    value={draft.bodies[language] ?? ''}
                    onChange={(e) => setText('bodies', language, e.target.value)}
                  />
                  <span className="ls-field-hint">{tr('pages.textHint')}</span>
                </label>
                <div className="ls-admin-actions">
                  <button
                    type="button"
                    className="ls-button ls-button--secondary"
                    aria-expanded={preview === language}
                    onClick={() => setPreview((p) => (p === language ? null : language))}
                  >
                    {preview === language ? tr('pages.hidePreview') : tr('pages.preview')}
                  </button>
                </div>
                {preview === language && (
                  <div
                    className="ls-prose ls-page-preview"
                    // Rendered without raw HTML (lib/markdown.ts), as on the page.
                    dangerouslySetInnerHTML={{
                      __html: renderMarkdown(draft.bodies[language] ?? ''),
                    }}
                  />
                )}
              </fieldset>
            );
          })}
          <label className="ls-field">
            <span className="ls-field-label">{tr('pages.slug')}</span>
            <input
              value={draft.slug}
              maxLength={80}
              placeholder={tr('pages.slugAuto')}
              onChange={(e) => setDraft((d) => ({ ...d, slug: e.target.value }))}
            />
            <span className="ls-field-hint">{tr('pages.slugHint')}</span>
          </label>
          <div className="ls-admin-actions">
            <button type="submit" className="ls-button ls-button--primary" disabled={busy}>
              {tr('pages.save')}
            </button>
            <button
              type="button"
              className="ls-button ls-button--secondary"
              onClick={() => setEditing(null)}
            >
              {tr('pages.cancel')}
            </button>
          </div>
        </form>
      )}

      {pages.length === 0 ? (
        <p className="ls-admin-lead">{tr('pages.nothing')}</p>
      ) : (
        <table className="ls-table">
          <thead>
            <tr>
              <th>{tr('pages.column.title')}</th>
              <th>{tr('pages.column.address')}</th>
              <th>
                <span className="ls-visually-hidden">{tr('pages.column.actions')}</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {pages.map((p) => (
              <tr key={p.slug}>
                <td>{titleOf(p)}</td>
                <td>
                  <a href={`/p/${p.slug}`}>
                    <code>/p/{p.slug}</code>
                  </a>
                </td>
                <td>
                  <span className="ls-admin-actions">
                    <button
                      type="button"
                      className="ls-button ls-button--secondary"
                      disabled={busy}
                      onClick={() => edit(p)}
                    >
                      {tr('pages.edit')}
                    </button>
                    <button
                      type="button"
                      className="ls-button ls-button--danger"
                      disabled={busy}
                      onClick={() => void remove(p)}
                    >
                      {tr('pages.delete')}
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
