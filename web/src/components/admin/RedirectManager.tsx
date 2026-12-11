// Redirects: old links that lead to an album, such as album links from a
// site Leafshutter replaced, and old slugs of renamed albums. Admins add old
// links, see when each was last used, and delete those nobody needs.
import { useState, type SubmitEvent } from 'react';

import { browserApi, csrfHeader } from '../../api/browser';
import type { components } from '../../api/schema';
import { t, type Language, type MessageKey } from '../../i18n';
import { StatusLine, type Status } from './StatusLine';

type Redirect = components['schemas']['Redirect'];
type Album = components['schemas']['Album'];

interface Props {
  lang: Language;
  redirects: Redirect[];
  albums: Album[];
}

export function RedirectManager({ lang, redirects: initial, albums }: Props) {
  const tr = (k: MessageKey, values?: Record<string, string>) => t(lang, k, values);
  const [redirects, setRedirects] = useState(initial);
  const [path, setPath] = useState('');
  const [album, setAlbum] = useState('');
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<Status>();
  const date = new Intl.DateTimeFormat(lang, { dateStyle: 'medium' });
  const sorted = [...albums].sort((a, b) => a.title.localeCompare(b.title, lang));

  async function add(event: SubmitEvent) {
    event.preventDefault();
    setBusy(true);
    setStatus(undefined);
    const { data, error } = await browserApi()
      .POST('/api/v1/admin/redirects', {
        params: { header: await csrfHeader() },
        body: { path, album },
      })
      .catch(() => ({ data: undefined, error: undefined }));
    setBusy(false);
    if (!data) {
      setStatus({ kind: 'error', text: error?.message || tr('settings.failed') });
      return;
    }
    setRedirects((list) => [data, ...list.filter((r) => r.path !== data.path)]);
    setPath('');
    setStatus({ kind: 'ok', text: tr('redirects.added', { path: data.path }) });
  }

  async function remove(redirect: Redirect) {
    if (!window.confirm(tr('redirects.deleteConfirm', { path: redirect.path }))) return;
    setBusy(true);
    const { response } = await browserApi()
      .DELETE('/api/v1/admin/redirects', {
        params: { query: { path: redirect.path }, header: await csrfHeader() },
      })
      .catch(() => ({ response: undefined }));
    setBusy(false);
    if (!response?.ok) {
      setStatus({ kind: 'error', text: tr('settings.failed') });
      return;
    }
    setRedirects((list) => list.filter((r) => r.path !== redirect.path));
    setStatus({ kind: 'ok', text: tr('redirects.deleted', { path: redirect.path }) });
  }

  return (
    <>
      <form className="ls-card ls-settings-card ls-form" onSubmit={(e) => void add(e)}>
        <h2>{tr('redirects.add')}</h2>
        <label className="ls-field">
          <span className="ls-field-label">{tr('redirects.oldLink')}</span>
          <input
            value={path}
            required
            maxLength={600}
            placeholder="/album/43n"
            onChange={(e) => setPath(e.target.value)}
          />
          <span className="ls-field-hint">{tr('redirects.oldLinkHint')}</span>
        </label>
        <label className="ls-field">
          <span className="ls-field-label">{tr('redirects.album')}</span>
          <select value={album} required onChange={(e) => setAlbum(e.target.value)}>
            <option value="">{tr('redirects.chooseAlbum')}</option>
            {sorted.map((a) => (
              <option key={a.id} value={a.id}>
                {a.title}
              </option>
            ))}
          </select>
          <span className="ls-field-hint">{tr('redirects.albumHint')}</span>
        </label>
        <button type="submit" className="ls-button ls-button--primary" disabled={busy}>
          {tr('redirects.save')}
        </button>
      </form>
      <StatusLine status={status} />
      {redirects.length === 0 ? (
        <p className="ls-admin-lead">{tr('redirects.nothing')}</p>
      ) : (
        <table className="ls-table">
          <thead>
            <tr>
              <th>{tr('redirects.oldLink')}</th>
              <th>{tr('redirects.target')}</th>
              <th>{tr('redirects.lastUsed')}</th>
              <th>
                <span className="ls-visually-hidden">{tr('redirects.delete')}</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {redirects.map((r) => (
              <tr key={r.path}>
                <td>
                  <code>{r.path}</code>
                </td>
                <td>
                  {r.target_kind === 'album'
                    ? (r.album_title ?? '—')
                    : r.target_kind === 'page'
                      ? tr('redirects.page', { name: `/p/${r.page ?? ''}` })
                      : tr('redirects.profile', { name: r.username ?? '' })}
                </td>
                <td>
                  {r.last_used_at ? date.format(new Date(r.last_used_at)) : tr('redirects.never')}
                </td>
                <td>
                  <button
                    type="button"
                    className="ls-button ls-button--secondary"
                    disabled={busy}
                    onClick={() => void remove(r)}
                  >
                    {tr('redirects.delete')}
                  </button>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </>
  );
}
