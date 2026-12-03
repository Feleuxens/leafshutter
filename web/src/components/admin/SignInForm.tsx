// The admin sign-in form. Runs in the browser, so the API sets the session
// cookie itself. Every failure shows the same message, so the form never
// tells whether an account exists.
import { useState, type FormEvent } from 'react';

import { browserApi, csrfHeader, setCsrf } from '../../api/browser';

interface Props {
  next: string;
  labels: {
    login: string;
    password: string;
    submit: string;
    working: string;
    failed: string;
    tooMany: string;
    unreachable: string;
  };
}

export function SignInForm({ next, labels }: Props) {
  const [error, setError] = useState<string>();
  const [busy, setBusy] = useState(false);

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const form = new FormData(event.currentTarget);
    setBusy(true);
    setError(undefined);
    try {
      const { data, response } = await browserApi().POST('/api/v1/auth/sign-in', {
        params: { header: await csrfHeader() },
        body: {
          login: String(form.get('login') ?? ''),
          password: String(form.get('password') ?? ''),
        },
      });
      if (data) {
        setCsrf(data.csrf_token);
        window.location.assign(next);
        return;
      }
      setError(response.status === 429 ? labels.tooMany : labels.failed);
    } catch {
      setError(labels.unreachable);
    }
    setBusy(false);
  }

  return (
    <form className="ls-form" onSubmit={submit} noValidate>
      <label className="ls-field">
        <span className="ls-field-label">{labels.login}</span>
        <input
          name="login"
          autoComplete="username"
          autoCapitalize="none"
          spellCheck={false}
          required
          autoFocus
        />
      </label>
      <label className="ls-field">
        <span className="ls-field-label">{labels.password}</span>
        <input name="password" type="password" autoComplete="current-password" required />
      </label>
      <p className="ls-form-error" role="alert">
        {error}
      </p>
      <button className="ls-button ls-button--primary" type="submit" disabled={busy}>
        {busy ? labels.working : labels.submit}
      </button>
    </form>
  );
}
