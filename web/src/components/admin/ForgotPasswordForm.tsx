// "Forgot password": asks for the account's email address. The answer is the
// same whether an account has this address or not, so the page never tells.
import { useState, type SubmitEvent } from 'react';

import { browserApi, csrfHeader } from '../../api/browser';
import { t, type Language } from '../../i18n';

interface Props {
  lang: Language;
}

export function ForgotPasswordForm({ lang }: Props) {
  const [state, setState] = useState<'form' | 'busy' | 'sent'>('form');
  const [error, setError] = useState<string>();

  async function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    const email = String(new FormData(event.currentTarget).get('email') ?? '').trim();
    if (!email) {
      setError(t(lang, 'forgot.empty'));
      return;
    }
    setState('busy');
    setError(undefined);
    try {
      const { response } = await browserApi().POST('/api/v1/auth/forgot-password', {
        params: { header: await csrfHeader() },
        body: { email, language: lang },
      });
      if (response.status === 202) {
        setState('sent');
        return;
      }
      setError(t(lang, response.status === 429 ? 'forgot.tooMany' : 'signin.unreachable'));
    } catch {
      setError(t(lang, 'signin.unreachable'));
    }
    setState('form');
  }

  if (state === 'sent') {
    return (
      <p className="ls-signin-note" role="status">
        {t(lang, 'forgot.sent')}
      </p>
    );
  }
  return (
    <form className="ls-form" onSubmit={submit} noValidate>
      <label className="ls-field">
        <span className="ls-field-label">{t(lang, 'forgot.email')}</span>
        <input
          name="email"
          type="email"
          autoComplete="email"
          autoCapitalize="none"
          spellCheck={false}
          required
          autoFocus
        />
      </label>
      <p className="ls-form-error" role="alert">
        {error}
      </p>
      <button className="ls-button ls-button--primary" type="submit" disabled={state === 'busy'}>
        {state === 'busy' ? t(lang, 'forgot.working') : t(lang, 'forgot.submit')}
      </button>
    </form>
  );
}
