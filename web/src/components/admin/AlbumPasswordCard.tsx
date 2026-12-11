// An album's password (#27): visitors type it before they see the album,
// its child albums and photos. Setting, changing or removing it takes effect
// at once and ends the access of everyone who typed the old one.
import { useState, type SubmitEvent } from 'react';

import { browserApi, csrfHeader } from '../../api/browser';
import { t, type Language, type MessageKey } from '../../i18n';
import { StatusLine, type Status } from './StatusLine';

interface Props {
  lang: Language;
  album: string;
  /** The album has a password of its own. */
  hasPassword: boolean;
  /** A password applies: its own, or that of an album it is in. */
  locked: boolean;
  /** The album is effectively private: only signed-in users with access
   * see it, and they never need the password. */
  isPrivate: boolean;
}

export function AlbumPasswordCard({ lang, album, hasPassword, locked, isPrivate }: Props) {
  const tr = (k: MessageKey, values?: Record<string, string>) => t(lang, k, values);
  const [own, setOwn] = useState(hasPassword);
  const [password, setPassword] = useState('');
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<Status>();

  async function save(value: string | null): Promise<void> {
    setBusy(true);
    setStatus(undefined);
    const { data, error } = await browserApi()
      .PUT('/api/v1/albums/{id}/password', {
        params: { path: { id: album }, header: await csrfHeader() },
        body: { password: value },
      })
      .catch(() => ({ data: undefined, error: undefined }));
    setBusy(false);
    if (!data) {
      setStatus({
        kind: 'error',
        text: `${tr('settings.failed')} ${error?.message ?? ''}`.trim(),
      });
      return;
    }
    setOwn(data.has_password === true);
    setPassword('');
    setStatus({
      kind: 'ok',
      text: tr(value === null ? 'albumPassword.removed' : 'albumPassword.saved'),
    });
  }

  function submit(event: SubmitEvent) {
    event.preventDefault();
    if (password.length < 4) {
      setStatus({ kind: 'error', text: tr('albumPassword.tooShort') });
      return;
    }
    if (own && !window.confirm(tr('albumPassword.changeConfirm'))) return;
    void save(password);
  }

  return (
    <section className="ls-card ls-settings-card ls-form">
      <h2>{tr('albumPassword.title')}</h2>
      <p className="ls-field-hint">{tr('albumPassword.lead')}</p>
      {own ? (
        <p className="ls-settings-note" role="note">
          {tr('albumPassword.set')}
        </p>
      ) : (
        locked && (
          <p className="ls-settings-note" role="note">
            {tr('albumPassword.inherited')}
          </p>
        )
      )}
      {isPrivate && <p className="ls-field-hint">{tr('albumPassword.private')}</p>}
      <form className="ls-form" onSubmit={submit}>
        <label className="ls-field">
          <span className="ls-field-label">
            {tr(own ? 'albumPassword.new' : 'albumPassword.label')}
          </span>
          <input
            type="text"
            value={password}
            minLength={4}
            maxLength={200}
            autoComplete="off"
            spellCheck={false}
            onChange={(e) => setPassword(e.target.value)}
          />
          <span className="ls-field-hint">{tr('albumPassword.hint')}</span>
        </label>
        <div className="ls-settings-actions">
          <button
            type="submit"
            className="ls-button ls-button--primary"
            disabled={busy || !password}
          >
            {tr(own ? 'albumPassword.change' : 'albumPassword.add')}
          </button>
          {own && (
            <button
              type="button"
              className="ls-button ls-button--danger"
              disabled={busy}
              onClick={() => {
                if (window.confirm(tr('albumPassword.removeConfirm'))) void save(null);
              }}
            >
              {tr('albumPassword.remove')}
            </button>
          )}
        </div>
      </form>
      <StatusLine status={status} />
    </section>
  );
}
