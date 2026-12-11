// The sign-in form. Runs in the browser, so the API sets the session cookie
// itself. Every failure of the password step shows the same message, so the
// form never tells whether an account exists. Accounts with a second factor
// (#19) then type a code or use a passkey; accounts that must add one do so
// here before they are signed in.
import { useState, type SubmitEvent } from 'react';

import { browserApi, csrfHeader, setCsrf } from '../../api/browser';
import type { components } from '../../api/schema';
import { t, type Language } from '../../i18n';
import { passkeysSupported, answerWithPasskey } from '../../lib/webauthn';
import { SecondFactors } from './SecondFactors';

type Step = components['schemas']['SignInStep'];
type Factors = components['schemas']['SecondFactors'];

interface Props {
  next: string;
  lang: Language;
}

export function SignInForm({ next, lang }: Props) {
  const api = browserApi();
  const [error, setError] = useState<string>();
  const [busy, setBusy] = useState(false);
  const [step, setStep] = useState<Step>();
  const [factors, setFactors] = useState<Factors>();
  const [code, setCode] = useState('');

  const done = (csrf: string) => {
    setCsrf(csrf);
    window.location.assign(next);
  };

  async function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    const form = new FormData(event.currentTarget);
    setBusy(true);
    setError(undefined);
    try {
      const { data, response } = await api.POST('/api/v1/auth/sign-in', {
        params: { header: await csrfHeader() },
        body: {
          login: String(form.get('login') ?? ''),
          password: String(form.get('password') ?? ''),
        },
      });
      if (data && 'step' in data) {
        setStep(data);
        if (data.step === 'add_second_factor') {
          const status = await api.GET('/api/v1/auth/second-factors');
          if (status.data) setFactors(status.data);
        }
      } else if (data) {
        done(data.csrf_token);
        return;
      } else {
        setError(t(lang, response.status === 429 ? 'signin.tooMany' : 'signin.failed'));
      }
    } catch {
      setError(t(lang, 'signin.unreachable'));
    }
    setBusy(false);
  }

  async function sendCode(event: SubmitEvent) {
    event.preventDefault();
    setBusy(true);
    setError(undefined);
    try {
      const { data, error: problem } = await api.POST('/api/v1/auth/sign-in/second-factor', {
        params: { header: await csrfHeader() },
        body: { code },
      });
      if (data) return done(data.csrf_token);
      setCode('');
      setError(t(lang, problem?.error === 'wrong_code' ? 'signin.wrongCode' : 'signin.expired'));
      if (problem?.error !== 'wrong_code') setStep(undefined);
    } catch {
      setError(t(lang, 'signin.unreachable'));
    }
    setBusy(false);
  }

  async function passkey() {
    setBusy(true);
    setError(undefined);
    try {
      const header = await csrfHeader();
      const start = await api.POST('/api/v1/auth/sign-in/passkey/start', { params: { header } });
      if (!start.data) {
        setError(t(lang, 'signin.expired'));
        setStep(undefined);
        return;
      }
      const credential = await answerWithPasskey(start.data.options);
      const { data } = await api.POST('/api/v1/auth/sign-in/passkey', {
        params: { header },
        body: { credential: credential as never },
      });
      if (data) return done(data.csrf_token);
      setError(t(lang, 'signin.passkeyFailed'));
    } catch {
      setError(t(lang, 'signin.passkeyFailed'));
    } finally {
      setBusy(false);
    }
  }

  if (step?.step === 'add_second_factor') {
    return factors ? (
      <SecondFactors lang={lang} initial={factors} enroll={{ next }} />
    ) : (
      <p className="ls-form-error" role="alert">
        {error ?? t(lang, 'signin.expired')}
      </p>
    );
  }

  if (step?.step === 'second_factor') {
    const canPasskey =
      step.methods.includes('passkey') && step.passkeys_available && passkeysSupported();
    const canCode = step.methods.includes('totp') || step.methods.includes('recovery_code');
    return (
      <div className="ls-form">
        <p className="ls-field-hint">{t(lang, 'signin.secondStep')}</p>
        {canPasskey && (
          <button
            type="button"
            className="ls-button ls-button--primary"
            disabled={busy}
            onClick={() => void passkey()}
          >
            {t(lang, 'signin.usePasskey')}
          </button>
        )}
        {canCode && (
          <form className="ls-form" onSubmit={(e) => void sendCode(e)} noValidate>
            <label className="ls-field">
              <span className="ls-field-label">
                {t(lang, step.methods.includes('totp') ? 'signin.code' : 'signin.recoveryCode')}
              </span>
              <input
                name="code"
                autoComplete="one-time-code"
                autoCapitalize="none"
                spellCheck={false}
                required
                autoFocus={!canPasskey}
                value={code}
                onChange={(e) => setCode(e.target.value)}
              />
              {step.methods.includes('recovery_code') && (
                <span className="ls-field-hint">{t(lang, 'signin.recoveryHint')}</span>
              )}
            </label>
            <button
              className={`ls-button ${canPasskey ? 'ls-button--secondary' : 'ls-button--primary'}`}
              type="submit"
              disabled={busy || !code.trim()}
            >
              {t(lang, 'signin.verify')}
            </button>
          </form>
        )}
        <p className="ls-form-error" role="alert">
          {error}
        </p>
      </div>
    );
  }

  return (
    <form className="ls-form" onSubmit={submit} noValidate>
      <label className="ls-field">
        <span className="ls-field-label">{t(lang, 'signin.login')}</span>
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
        <span className="ls-field-label">{t(lang, 'signin.password')}</span>
        <input name="password" type="password" autoComplete="current-password" required />
      </label>
      <p className="ls-form-error" role="alert">
        {error}
      </p>
      <button className="ls-button ls-button--primary" type="submit" disabled={busy}>
        {busy ? t(lang, 'signin.working') : t(lang, 'signin.submit')}
      </button>
    </form>
  );
}
