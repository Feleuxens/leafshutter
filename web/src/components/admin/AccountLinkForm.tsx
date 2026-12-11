// The form behind an invite link (create an account) or a password reset
// link (choose a new password). The token in the link is the permission.
import { useState, type SubmitEvent } from 'react';

import { browserApi, csrfHeader } from '../../api/browser';
import { t, type Language } from '../../i18n';

interface Props {
  lang: Language;
  kind: 'invite' | 'reset';
  token: string;
  /** The operator's privacy policy, when one is set; linked on invites. */
  privacyUrl?: string;
}

export function AccountLinkForm({ lang, kind, token, privacyUrl }: Props) {
  const [error, setError] = useState<string>();
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState(false);

  async function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    const form = new FormData(event.currentTarget);
    const value = (name: string) => String(form.get(name) ?? '');
    if (value('password') !== value('confirm')) {
      setError(t(lang, 'account.mismatch'));
      return;
    }
    setBusy(true);
    setError(undefined);
    const header = await csrfHeader();
    const api = browserApi();
    const params = { path: { token }, header };
    const { response, error: problem } = await (
      kind === 'invite'
        ? api.POST('/api/v1/invites/{token}', {
            params,
            body: {
              display_name: value('name'),
              username: value('username'),
              email: value('email'),
              password: value('password'),
            },
          })
        : api.POST('/api/v1/password-resets/{token}', {
            params,
            body: { password: value('password') },
          })
    ).catch(() => ({ response: undefined, error: undefined }));
    setBusy(false);
    if (response?.ok) {
      setDone(true);
      return;
    }
    // The API's message names the field or the problem (taken, used, too short).
    setError(problem?.message ?? t(lang, 'signin.unreachable'));
  }

  if (done) {
    return (
      <div className="ls-form">
        <p role="status">
          {t(lang, kind === 'invite' ? 'account.created' : 'account.passwordSet')}
        </p>
        <a className="ls-button ls-button--primary" href="/login">
          {t(lang, 'signin.submit')}
        </a>
      </div>
    );
  }

  return (
    <form className="ls-form" onSubmit={submit}>
      {kind === 'invite' && (
        <>
          <label className="ls-field">
            <span className="ls-field-label">{t(lang, 'account.name')}</span>
            <input name="name" autoComplete="name" maxLength={100} required autoFocus />
          </label>
          <label className="ls-field">
            <span className="ls-field-label">{t(lang, 'account.username')}</span>
            <input
              name="username"
              autoComplete="username"
              autoCapitalize="none"
              spellCheck={false}
              pattern="[a-z0-9][a-z0-9_\-]{1,31}"
              required
            />
            <span className="ls-field-hint">{t(lang, 'account.usernameHint')}</span>
          </label>
          <label className="ls-field">
            <span className="ls-field-label">{t(lang, 'account.email')}</span>
            <input name="email" type="email" autoComplete="email" required />
            <span className="ls-field-hint">{t(lang, 'account.emailHint')}</span>
          </label>
        </>
      )}
      <label className="ls-field">
        <span className="ls-field-label">{t(lang, 'account.password')}</span>
        <input
          name="password"
          type="password"
          autoComplete="new-password"
          minLength={10}
          required
          autoFocus={kind === 'reset'}
        />
        <span className="ls-field-hint">{t(lang, 'account.passwordHint')}</span>
      </label>
      <label className="ls-field">
        <span className="ls-field-label">{t(lang, 'account.confirm')}</span>
        <input name="confirm" type="password" autoComplete="new-password" required />
      </label>
      {kind === 'invite' && (
        // Where the account data is collected, say what it is used for (Art. 13 GDPR).
        <p className="ls-field-hint">
          {t(lang, 'account.privacy')}
          {privacyUrl && (
            <>
              {' '}
              <a href={privacyUrl}>{t(lang, 'account.privacyLink')}</a>
            </>
          )}
        </p>
      )}
      <p className="ls-form-error" role="alert">
        {error}
      </p>
      <button className="ls-button ls-button--primary" type="submit" disabled={busy}>
        {t(lang, kind === 'invite' ? 'account.create' : 'account.setPassword')}
      </button>
    </form>
  );
}
