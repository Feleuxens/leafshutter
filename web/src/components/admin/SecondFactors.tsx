// Second factors (#19): passkeys and an authenticator app, and the
// recovery codes that come with the first one. In the profile it manages
// them; while signing in (`enroll`) it adds the first one an account must
// have, which finishes the sign-in.
import { useState, type SubmitEvent } from 'react';

import { browserApi, csrfHeader, setCsrf } from '../../api/browser';
import type { components } from '../../api/schema';
import { t, type Language, type MessageKey } from '../../i18n';
import { noticeText } from '../../lib/notice';
import { createPasskey, passkeysSupported, answerWithPasskey } from '../../lib/webauthn';
import { StatusLine, type Status } from './StatusLine';

type Factors = components['schemas']['SecondFactors'];
type Setup = components['schemas']['TotpSetup'];
type Enrolled = components['schemas']['Enrolled'];

interface Props {
  lang: Language;
  initial: Factors;
  /** Adding the first one finishes a sign-in; then go here. */
  enroll?: { next: string };
}

export function SecondFactors({ lang, initial, enroll }: Props) {
  const tr = (k: MessageKey, values?: Record<string, string>) => t(lang, k, values);
  const api = browserApi();
  const [factors, setFactors] = useState(initial);
  const [setup, setSetup] = useState<Setup>();
  const [code, setCode] = useState('');
  const [name, setName] = useState('');
  const [codes, setCodes] = useState<string[]>();
  const [password, setPassword] = useState('');
  const [confirming, setConfirming] = useState<() => Promise<void>>();
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<Status>();
  const passkeys = factors.passkeys_available && passkeysSupported();
  const fail = (error: { message?: string; error?: string } | undefined) =>
    setStatus({
      kind: 'error',
      text: error?.error
        ? noticeText(lang, { code: error.error, message: error.message ?? '' })
        : tr('settings.failed'),
    });

  async function reload() {
    const { data } = await api.GET('/api/v1/auth/second-factors');
    if (data) setFactors(data);
  }

  /** After adding one: the recovery codes, if any, and the new session. */
  async function added(data: Enrolled, done: MessageKey) {
    if (data.session) setCsrf(data.session.csrf_token);
    if (data.recovery_codes) setCodes(data.recovery_codes);
    else if (enroll) window.location.assign(enroll.next);
    setStatus({ kind: 'ok', text: tr(done) });
    if (!enroll) await reload();
  }

  async function startTotp() {
    setBusy(true);
    setStatus(undefined);
    const { data, error } = await api.POST('/api/v1/auth/totp/start', {
      params: { header: await csrfHeader() },
    });
    setBusy(false);
    if (data) setSetup(data);
    else fail(error);
  }

  async function confirmTotp(event: SubmitEvent) {
    event.preventDefault();
    setBusy(true);
    setStatus(undefined);
    const { data } = await api.POST('/api/v1/auth/totp', {
      params: { header: await csrfHeader() },
      body: { code },
    });
    setBusy(false);
    setCode('');
    if (!data) {
      setStatus({ kind: 'error', text: tr('factors.wrongCode') });
      return;
    }
    setSetup(undefined);
    await added(data, 'factors.totpAdded');
  }

  async function addPasskey(event: SubmitEvent) {
    event.preventDefault();
    setBusy(true);
    setStatus(undefined);
    try {
      const header = await csrfHeader();
      const start = await api.POST('/api/v1/auth/passkeys/start', {
        params: { header },
        body: { name: name.trim() || tr('factors.passkeyDefault') },
      });
      if (!start.data) return fail(start.error);
      const credential = await createPasskey(start.data.options);
      const { data, error } = await api.POST('/api/v1/auth/passkeys', {
        params: { header },
        body: { credential: credential as never },
      });
      if (!data) return fail(error);
      setName('');
      await added(data, 'factors.passkeyAdded');
    } catch {
      setStatus({ kind: 'error', text: tr('factors.passkeyCancelled') });
    } finally {
      setBusy(false);
    }
  }

  /** Runs `action` once the password or a passkey is confirmed. */
  async function confirmed(action: () => Promise<void>) {
    setStatus(undefined);
    setConfirming(() => action);
  }

  async function reauthenticate(event?: SubmitEvent, withPasskey = false) {
    event?.preventDefault();
    if (!confirming) return;
    setBusy(true);
    setStatus(undefined);
    try {
      const header = await csrfHeader();
      let ok = false;
      if (withPasskey) {
        const start = await api.POST('/api/v1/auth/reauthenticate/passkey/start', {
          params: { header },
        });
        if (start.data) {
          const credential = await answerWithPasskey(start.data.options);
          const done = await api.POST('/api/v1/auth/reauthenticate/passkey', {
            params: { header },
            body: { credential: credential as never },
          });
          ok = !done.error;
        }
      } else {
        const done = await api.POST('/api/v1/auth/reauthenticate', {
          params: { header },
          body: { password },
        });
        ok = !done.error;
      }
      setPassword('');
      if (!ok) {
        setStatus({ kind: 'error', text: tr('factors.reauthFailed') });
        return;
      }
      const action = confirming;
      setConfirming(undefined);
      await action();
    } catch {
      setStatus({ kind: 'error', text: tr('factors.passkeyCancelled') });
    } finally {
      setBusy(false);
    }
  }

  const removeTotp = () =>
    confirmed(async () => {
      const { error } = await api.DELETE('/api/v1/auth/totp', {
        params: { header: await csrfHeader() },
      });
      if (error) return fail(error);
      setStatus({ kind: 'ok', text: tr('factors.removed') });
      await reload();
    });

  const removePasskey = (id: string) =>
    confirmed(async () => {
      const { error } = await api.DELETE('/api/v1/auth/passkeys/{id}', {
        params: { path: { id }, header: await csrfHeader() },
      });
      if (error) return fail(error);
      setStatus({ kind: 'ok', text: tr('factors.removed') });
      await reload();
    });

  const renewCodes = () =>
    confirmed(async () => {
      const { data, error } = await api.POST('/api/v1/auth/recovery-codes', {
        params: { header: await csrfHeader() },
      });
      if (!data) return fail(error);
      setCodes(data.recovery_codes);
      await reload();
    });

  const date = new Intl.DateTimeFormat(lang, { dateStyle: 'medium' });

  if (codes) {
    return (
      <section className="ls-card ls-settings-card ls-form" aria-labelledby="ls-codes">
        <h2 id="ls-codes">{tr('factors.codesTitle')}</h2>
        <p className="ls-field-hint">{tr('factors.codesHint')}</p>
        <ul className="ls-recovery-codes" role="list">
          {codes.map((c) => (
            <li key={c}>
              <code>{c}</code>
            </li>
          ))}
        </ul>
        <div className="ls-settings-actions">
          <button
            type="button"
            className="ls-button ls-button--secondary"
            onClick={() => void navigator.clipboard?.writeText(codes.join('\n'))}
          >
            {tr('factors.codesCopy')}
          </button>
          <button
            type="button"
            className="ls-button ls-button--primary"
            onClick={() => (enroll ? window.location.assign(enroll.next) : setCodes(undefined))}
          >
            {tr('factors.codesSaved')}
          </button>
        </div>
      </section>
    );
  }

  return (
    <section className="ls-card ls-settings-card ls-form" aria-labelledby="ls-factors">
      <h2 id="ls-factors">{tr(enroll ? 'factors.enrollTitle' : 'factors.title')}</h2>
      <p className="ls-field-hint">{tr(enroll ? 'factors.enrollLead' : 'factors.lead')}</p>
      {!enroll && factors.required && (
        <p className="ls-settings-note" role="note">
          {tr('factors.required')}
        </p>
      )}

      {confirming && (
        <form className="ls-form ls-reauth" onSubmit={(e) => void reauthenticate(e)}>
          <p className="ls-field-hint">{tr('factors.reauthLead')}</p>
          <label className="ls-field">
            <span className="ls-field-label">{tr('factors.reauthPassword')}</span>
            <input
              type="password"
              autoComplete="current-password"
              value={password}
              onChange={(e) => setPassword(e.target.value)}
            />
          </label>
          <div className="ls-settings-actions">
            <button type="submit" className="ls-button ls-button--primary" disabled={busy}>
              {tr('factors.reauthConfirm')}
            </button>
            {passkeys && factors.passkeys.length > 0 && (
              <button
                type="button"
                className="ls-button ls-button--secondary"
                disabled={busy}
                onClick={() => void reauthenticate(undefined, true)}
              >
                {tr('factors.reauthPasskey')}
              </button>
            )}
            <button
              type="button"
              className="ls-button ls-button--secondary"
              onClick={() => setConfirming(undefined)}
            >
              {tr('factors.cancel')}
            </button>
          </div>
        </form>
      )}

      <h3>{tr('factors.passkeys')}</h3>
      <p className="ls-field-hint">{tr('factors.passkeysHint')}</p>
      {factors.passkeys.length > 0 && (
        <ul className="ls-overview-list" role="list">
          {factors.passkeys.map((p) => (
            <li key={p.id} className="ls-session">
              <span className="ls-session-about">
                <strong>{p.name}</strong>
                <span className="ls-meta">
                  {tr('factors.passkeyAddedOn', { date: date.format(new Date(p.created_at)) })}
                  {p.last_used_at &&
                    ` · ${tr('factors.passkeyUsedOn', { date: date.format(new Date(p.last_used_at)) })}`}
                </span>
              </span>
              {!enroll && (
                <button
                  type="button"
                  className="ls-button ls-button--danger"
                  disabled={busy}
                  onClick={() => void removePasskey(p.id)}
                >
                  {tr('factors.remove')}
                </button>
              )}
            </li>
          ))}
        </ul>
      )}
      {passkeys ? (
        <form className="ls-form" onSubmit={(e) => void addPasskey(e)}>
          <label className="ls-field">
            <span className="ls-field-label">{tr('factors.passkeyName')}</span>
            <input
              value={name}
              maxLength={100}
              placeholder={tr('factors.passkeyDefault')}
              onChange={(e) => setName(e.target.value)}
            />
          </label>
          <div className="ls-settings-actions">
            <button type="submit" className="ls-button ls-button--secondary" disabled={busy}>
              {tr('factors.passkeyAdd')}
            </button>
          </div>
        </form>
      ) : (
        <p className="ls-field-hint">
          {tr(factors.passkeys_available ? 'factors.passkeysBrowser' : 'factors.passkeysOff')}
        </p>
      )}

      <h3>{tr('factors.totp')}</h3>
      <p className="ls-field-hint">{tr('factors.totpHint')}</p>
      {factors.totp ? (
        <div className="ls-settings-actions">
          <span className="ls-meta">{tr('factors.totpOn')}</span>
          {!enroll && (
            <button
              type="button"
              className="ls-button ls-button--danger"
              disabled={busy}
              onClick={() => void removeTotp()}
            >
              {tr('factors.remove')}
            </button>
          )}
        </div>
      ) : setup ? (
        <form className="ls-form ls-totp-setup" onSubmit={(e) => void confirmTotp(e)}>
          <img
            className="ls-totp-qr"
            src={`data:image/svg+xml;base64,${btoa(setup.qr_svg)}`}
            alt={tr('factors.totpQr')}
            width={192}
            height={192}
          />
          <p className="ls-field-hint">
            {tr('factors.totpSecret')} <code className="ls-totp-secret">{setup.secret}</code>
          </p>
          <label className="ls-field">
            <span className="ls-field-label">{tr('factors.totpCode')}</span>
            <input
              inputMode="numeric"
              autoComplete="one-time-code"
              maxLength={8}
              value={code}
              onChange={(e) => setCode(e.target.value)}
            />
          </label>
          <div className="ls-settings-actions">
            <button type="submit" className="ls-button ls-button--primary" disabled={busy}>
              {tr('factors.totpConfirm')}
            </button>
          </div>
        </form>
      ) : (
        <div className="ls-settings-actions">
          <button
            type="button"
            className="ls-button ls-button--secondary"
            disabled={busy}
            onClick={() => void startTotp()}
          >
            {tr('factors.totpAdd')}
          </button>
        </div>
      )}

      {!enroll && (factors.totp || factors.passkeys.length > 0) && (
        <>
          <h3>{tr('factors.codes')}</h3>
          <p className="ls-field-hint">
            {tr('factors.codesLeft', { count: String(factors.recovery_codes) })}
          </p>
          <div className="ls-settings-actions">
            <button
              type="button"
              className="ls-button ls-button--secondary"
              disabled={busy}
              onClick={() => void renewCodes()}
            >
              {tr('factors.codesRenew')}
            </button>
          </div>
        </>
      )}
      <StatusLine status={status} />
    </section>
  );
}
