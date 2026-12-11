// The password form in front of a password-protected album: sends the
// password to the API, which remembers the unlock for this browser session,
// then reloads the page the visitor asked for.
import { useState, type SubmitEvent } from 'react';

import { browserApi, csrfHeader } from '../../api/browser';
import { t, type Language } from '../../i18n/public';

interface Props {
  lang: Language;
  /** The album's short ID. */
  album: string;
  /** The secret from the album's URL, for unlisted albums. */
  secret?: string;
}

type Problem = 'wrong' | 'tooMany' | 'failed';

export function AlbumPassword({ lang, album, secret }: Props) {
  const [password, setPassword] = useState('');
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<Problem>();

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    if (!password) return;
    setBusy(true);
    setProblem(undefined);
    try {
      const { error, response } = await browserApi().POST('/api/v1/albums/{id}/unlock', {
        params: { path: { id: album }, header: await csrfHeader() },
        body: { password, secret: secret ?? null },
      });
      if (!error) {
        // The album, or the next password on its path.
        window.location.reload();
        return;
      }
      setProblem(
        error.error === 'wrong_password' ? 'wrong' : response.status === 429 ? 'tooMany' : 'failed',
      );
    } catch {
      setProblem('failed');
    }
    setPassword('');
    setBusy(false);
  }

  return (
    <form className="ls-password-form" onSubmit={(e) => void submit(e)}>
      <label className="ls-field">
        <span className="ls-field-label">{t(lang, 'password.label')}</span>
        <input
          type="password"
          name="password"
          autoComplete="current-password"
          value={password}
          required
          maxLength={200}
          aria-invalid={problem === 'wrong' || undefined}
          aria-describedby={problem ? 'ls-password-problem' : undefined}
          onChange={(e) => setPassword(e.target.value)}
        />
      </label>
      {problem && (
        <p className="ls-form-error" id="ls-password-problem" role="alert">
          {t(lang, `password.${problem}`)}
        </p>
      )}
      <button type="submit" className="ls-button ls-button--primary" disabled={busy || !password}>
        {t(lang, 'password.submit')}
      </button>
    </form>
  );
}
