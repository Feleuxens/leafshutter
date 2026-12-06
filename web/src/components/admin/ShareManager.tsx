// Sharing a private album with users (#28): the owner adds users by their
// username as viewer or editor, changes the role, and removes shares.
// Removing a share takes effect with the user's next request.
import { useState, type FormEvent } from 'react';

import { browserApi, csrfHeader } from '../../api/browser';
import type { components } from '../../api/schema';
import { t, type Language, type MessageKey } from '../../i18n';
import { noticeText } from '../../lib/notice';
import { StatusLine, type Status } from './StatusLine';

type AlbumShares = components['schemas']['AlbumShares'];
type Role = components['schemas']['ShareRoleName'];

interface Props {
  lang: Language;
  album: string;
  initial: AlbumShares;
}

export function ShareManager({ lang, album, initial }: Props) {
  const tr = (k: MessageKey, values?: Record<string, string>) => t(lang, k, values);
  const [shares, setShares] = useState(initial);
  const [username, setUsername] = useState('');
  const [role, setRole] = useState<Role>('viewer');
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<Status>();

  async function put(name: string, newRole: Role): Promise<boolean> {
    setBusy(true);
    setStatus(undefined);
    const { data, error } = await browserApi()
      .PUT('/api/v1/albums/{id}/shares/{username}', {
        params: { path: { id: album, username: name }, header: await csrfHeader() },
        body: { role: newRole },
      })
      .catch(() => ({ data: undefined, error: undefined }));
    setBusy(false);
    if (!data) {
      setStatus({
        kind: 'error',
        text: error
          ? noticeText(lang, { code: error.error, message: error.message, params: error.params })
          : tr('settings.failed'),
      });
      return false;
    }
    setShares(data);
    return true;
  }

  async function add(event: FormEvent) {
    event.preventDefault();
    const name = username.trim();
    if (!name) return;
    if (await put(name, role)) {
      setUsername('');
      setStatus({ kind: 'ok', text: tr('shares.added', { name }) });
    }
  }

  async function change(name: string, newRole: Role) {
    if (await put(name, newRole)) {
      setStatus({ kind: 'ok', text: tr('shares.changed', { name }) });
    }
  }

  async function remove(name: string) {
    if (!window.confirm(tr('shares.removeConfirm', { name }))) return;
    setBusy(true);
    setStatus(undefined);
    const { response } = await browserApi()
      .DELETE('/api/v1/albums/{id}/shares/{username}', {
        params: { path: { id: album, username: name }, header: await csrfHeader() },
      })
      .catch(() => ({ response: undefined }));
    setBusy(false);
    if (!response?.ok) {
      setStatus({ kind: 'error', text: tr('settings.failed') });
      return;
    }
    setShares((s) => ({ ...s, shares: s.shares.filter((x) => x.username !== name) }));
    setStatus({ kind: 'ok', text: tr('shares.removed', { name }) });
  }

  return (
    <section className="ls-card ls-settings-card ls-form">
      <h2>{tr('shares.title')}</h2>
      <p className="ls-field-hint">{tr('shares.lead')}</p>
      {!shares.active && <p className="ls-field-hint">{tr('shares.inactive')}</p>}
      {shares.shares.length > 0 && (
        <table className="ls-table ls-share-table">
          <thead>
            <tr>
              <th>{tr('shares.user')}</th>
              <th>{tr('shares.role')}</th>
              <th>
                <span className="ls-visually-hidden">{tr('shares.remove')}</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {shares.shares.map((s) => (
              <tr key={s.username}>
                <td>
                  {s.name} <span className="ls-album-meta">@{s.username}</span>
                </td>
                <td>
                  <select
                    value={s.role}
                    disabled={busy}
                    aria-label={tr('shares.roleFor', { name: s.name })}
                    onChange={(e) => void change(s.username, e.target.value as Role)}
                  >
                    <option value="viewer">{tr('shares.viewer')}</option>
                    <option value="editor">{tr('shares.editor')}</option>
                  </select>
                </td>
                <td>
                  <button
                    type="button"
                    className="ls-button ls-button--secondary"
                    disabled={busy}
                    onClick={() => void remove(s.username)}
                  >
                    {tr('shares.remove')}
                  </button>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      {shares.active && (
        <form className="ls-form" onSubmit={(e) => void add(e)}>
          <label className="ls-field">
            <span className="ls-field-label">{tr('shares.username')}</span>
            <input
              value={username}
              required
              maxLength={32}
              autoComplete="off"
              onChange={(e) => setUsername(e.target.value)}
            />
          </label>
          <label className="ls-field">
            <span className="ls-field-label">{tr('shares.role')}</span>
            <select value={role} onChange={(e) => setRole(e.target.value as Role)}>
              <option value="viewer">{tr('shares.viewer')}</option>
              <option value="editor">{tr('shares.editor')}</option>
            </select>
            <span className="ls-field-hint">{tr('shares.roleHint')}</span>
          </label>
          <div className="ls-settings-actions">
            <button type="submit" className="ls-button ls-button--primary" disabled={busy}>
              {tr('shares.add')}
            </button>
          </div>
        </form>
      )}
      <StatusLine status={status} />
    </section>
  );
}
