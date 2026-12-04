// Email settings: the mail server, the sender, and a test email that shows
// the server's answer. The password is sent once and never shown again.
import { useState, type FormEvent } from 'react';

import { browserApi, csrfHeader } from '../../api/browser';
import { t, type Language, type MessageKey } from '../../i18n';

export interface EmailValues {
  'smtp.host': string;
  'smtp.port': number;
  'smtp.encryption': string;
  'smtp.username': string;
  'smtp.from': string;
}

type Key = keyof EmailValues;

interface Props {
  lang: Language;
  initial: EmailValues;
  passwordSet: boolean;
  /** LEAFSHUTTER_PUBLIC_URL, which links in emails need. */
  publicUrl: string | null;
}

const ENCRYPTIONS = ['starttls', 'tls', 'none'] as const;

export function EmailSettings({ lang, initial, passwordSet: initialSet, publicUrl }: Props) {
  const tr = (key: MessageKey, values?: Record<string, string>) => t(lang, key, values);
  const [values, setValues] = useState(initial);
  const [saved, setSaved] = useState(initial);
  const [password, setPassword] = useState('');
  const [passwordSet, setPasswordSet] = useState(initialSet);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<{ kind: 'ok' | 'error'; text: string }>();
  const [test, setTest] = useState<{ kind: 'ok' | 'error'; text: string }>();

  const changed = (Object.keys(values) as Key[]).filter((k) => values[k] !== saved[k]);
  const dirty = changed.length > 0 || password !== '';
  const configured = saved['smtp.host'].trim() !== '' && saved['smtp.from'].trim() !== '';
  const set = <K extends Key>(key: K, value: EmailValues[K]) =>
    setValues((v) => ({ ...v, [key]: value }));

  async function put(key: string, value: unknown): Promise<string | undefined> {
    const { response, error } = await browserApi()
      .PUT('/api/v1/admin/settings/{key}', {
        params: { path: { key }, header: await csrfHeader() },
        body: { value: value as never },
      })
      .catch(() => ({ response: undefined, error: { message: tr('settings.failed') } }));
    return response?.ok ? undefined : (error?.message ?? tr('settings.failed'));
  }

  async function save(event: FormEvent) {
    event.preventDefault();
    setBusy(true);
    setStatus(undefined);
    for (const key of changed) {
      const value = key === 'smtp.port' ? Number(values[key]) : values[key];
      const error = await put(key, value);
      if (error) {
        setStatus({ kind: 'error', text: `${tr(`email.label.${key}` as MessageKey)}: ${error}` });
        setBusy(false);
        return;
      }
      setSaved((s) => ({ ...s, [key]: values[key] }));
    }
    if (password !== '') {
      const error = await put('smtp.password', password);
      if (error) {
        setStatus({ kind: 'error', text: `${tr('email.label.smtp.password')}: ${error}` });
        setBusy(false);
        return;
      }
      setPassword('');
      setPasswordSet(true);
    }
    setStatus({ kind: 'ok', text: tr('site.saved') });
    setBusy(false);
  }

  async function removePassword() {
    setBusy(true);
    const { response } = await browserApi()
      .DELETE('/api/v1/admin/settings/{key}', {
        params: { path: { key: 'smtp.password' }, header: await csrfHeader() },
      })
      .catch(() => ({ response: undefined }));
    setBusy(false);
    if (response?.ok) {
      setPasswordSet(false);
      setStatus({ kind: 'ok', text: tr('email.passwordRemoved') });
    } else {
      setStatus({ kind: 'error', text: tr('settings.failed') });
    }
  }

  async function sendTest() {
    setBusy(true);
    setTest(undefined);
    const { data, error } = await browserApi()
      .POST('/api/v1/admin/email/test', {
        params: { header: await csrfHeader() },
        body: { language: lang },
      })
      .catch(() => ({ data: undefined, error: { message: tr('settings.failed') } }));
    setBusy(false);
    if (data?.sent) {
      setTest({ kind: 'ok', text: tr('email.testSent', { address: data.to }) });
    } else {
      setTest({
        kind: 'error',
        text: tr('email.testFailed', { error: data?.error ?? error?.message ?? '' }),
      });
    }
  }

  return (
    <form className="ls-settings" onSubmit={(e) => void save(e)} noValidate>
      <section className="ls-card ls-settings-card">
        <h2>{tr('email.server')}</h2>
        <p className="ls-field-hint">{tr('email.hint')}</p>
        {!publicUrl && <p className="ls-form-error">{tr('email.noPublicUrl')}</p>}
        <div className="ls-settings-grid">
          <label className="ls-field">
            <span className="ls-field-label">{tr('email.label.smtp.host')}</span>
            <input
              value={values['smtp.host']}
              autoCapitalize="none"
              spellCheck={false}
              placeholder="smtp.example.com"
              onChange={(e) => set('smtp.host', e.target.value)}
            />
          </label>
          <label className="ls-field">
            <span className="ls-field-label">{tr('email.label.smtp.port')}</span>
            <input
              value={values['smtp.port']}
              inputMode="numeric"
              onChange={(e) => set('smtp.port', Number(e.target.value.replace(/\D/g, '')) || 0)}
            />
          </label>
          <label className="ls-field">
            <span className="ls-field-label">{tr('email.label.smtp.encryption')}</span>
            <select
              value={values['smtp.encryption']}
              onChange={(e) => set('smtp.encryption', e.target.value)}
            >
              {ENCRYPTIONS.map((option) => (
                <option key={option} value={option}>
                  {tr(`email.encryption.${option}` as MessageKey)}
                </option>
              ))}
            </select>
          </label>
          <label className="ls-field">
            <span className="ls-field-label">{tr('email.label.smtp.username')}</span>
            <input
              value={values['smtp.username']}
              autoComplete="off"
              autoCapitalize="none"
              spellCheck={false}
              onChange={(e) => set('smtp.username', e.target.value)}
            />
          </label>
          <label className="ls-field">
            <span className="ls-field-label">{tr('email.label.smtp.password')}</span>
            <input
              type="password"
              value={password}
              autoComplete="new-password"
              placeholder={passwordSet ? tr('email.passwordStored') : ''}
              onChange={(e) => setPassword(e.target.value)}
            />
            <span className="ls-field-hint">{tr('email.passwordHint')}</span>
            {passwordSet && (
              <button
                type="button"
                className="ls-link-button"
                disabled={busy}
                onClick={() => void removePassword()}
              >
                {tr('email.removePassword')}
              </button>
            )}
          </label>
          <label className="ls-field ls-settings-wide">
            <span className="ls-field-label">{tr('email.label.smtp.from')}</span>
            <input
              value={values['smtp.from']}
              autoCapitalize="none"
              spellCheck={false}
              placeholder="Photos <photos@example.com>"
              onChange={(e) => set('smtp.from', e.target.value)}
            />
            <span className="ls-field-hint">{tr('email.fromHint')}</span>
          </label>
        </div>
      </section>

      <section className="ls-card ls-settings-card">
        <h2>{tr('email.test')}</h2>
        <p className="ls-field-hint">{tr('email.testHint')}</p>
        <button
          type="button"
          className="ls-button ls-button--secondary"
          disabled={busy || !configured || dirty}
          onClick={() => void sendTest()}
        >
          {tr('email.sendTest')}
        </button>
        {(!configured || dirty) && (
          <p className="ls-field-hint">
            {tr(configured ? 'email.saveFirst' : 'email.notConfigured')}
          </p>
        )}
        <p
          className={test?.kind === 'error' ? 'ls-form-error' : 'ls-settings-status'}
          role="status"
        >
          {test?.text}
        </p>
      </section>

      <p
        className={status?.kind === 'error' ? 'ls-form-error' : 'ls-settings-status'}
        role="status"
      >
        {status?.text}
      </p>
      <div className="ls-settings-actions">
        <span className="ls-settings-dirty" aria-live="polite">
          {dirty ? tr('settings.unsaved') : ''}
        </span>
        <button type="submit" className="ls-button ls-button--primary" disabled={busy || !dirty}>
          {busy ? tr('settings.saving') : tr('settings.save')}
        </button>
      </div>
    </form>
  );
}
