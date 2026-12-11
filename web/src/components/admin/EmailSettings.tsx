// Email settings: the mail server, the sender, and a test email that shows
// the server's answer. The password is sent once and never shown again.
import { useState, type SubmitEvent } from 'react';

import { browserApi, csrfHeader, saveSetting } from '../../api/browser';
import { t, type Language, type MessageKey } from '../../i18n';
import { StatusLine, type Status } from './StatusLine';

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
  const [status, setStatus] = useState<Status>();
  const [test, setTest] = useState<Status>();

  const changed = (Object.keys(values) as Key[]).filter((k) => values[k] !== saved[k]);
  const dirty = changed.length > 0 || password !== '';
  const configured = saved['smtp.host'].trim() !== '' && saved['smtp.from'].trim() !== '';
  const set = <K extends Key>(key: K, value: EmailValues[K]) =>
    setValues((v) => ({ ...v, [key]: value }));

  async function save(event: SubmitEvent) {
    event.preventDefault();
    setBusy(true);
    setStatus(undefined);
    // The password is one more key, sent only when typed.
    const keys: string[] = [...changed, ...(password ? ['smtp.password'] : [])];
    for (const key of keys) {
      const value =
        key === 'smtp.password'
          ? password
          : key === 'smtp.port'
            ? Number(values['smtp.port'])
            : values[key as Key];
      const error = await saveSetting(key, value);
      if (error !== undefined) {
        const label = tr(`email.label.${key}` as MessageKey);
        setStatus({ kind: 'error', text: `${label}: ${error || tr('settings.failed')}` });
        setBusy(false);
        return;
      }
      if (key === 'smtp.password') {
        setPassword('');
        setPasswordSet(true);
      } else {
        setSaved((s) => ({ ...s, [key]: values[key as Key] }));
      }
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
        <StatusLine status={test} />
      </section>

      <StatusLine status={status} />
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
