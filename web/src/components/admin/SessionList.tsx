// The user's active sessions: device, when they logged in and when the
// session was last used. Other sessions can be ended one by one or all at
// once; this device logs out through the menu.
import { useState } from 'react';

import { browserApi, csrfHeader } from '../../api/browser';
import type { components } from '../../api/schema';
import { t, type Language, type MessageKey } from '../../i18n';

type Session = components['schemas']['SessionEntry'];

interface Props {
  lang: Language;
  initial: Session[];
}

export function SessionList({ lang, initial }: Props) {
  const tr = (k: MessageKey, values?: Record<string, string>) => t(lang, k, values);
  const [sessions, setSessions] = useState(initial);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<{ kind: 'ok' | 'error'; text: string }>();
  const date = new Intl.DateTimeFormat(lang, { dateStyle: 'medium', timeStyle: 'short' });
  const others = sessions.filter((s) => !s.current);

  async function end(session: Session) {
    setBusy(true);
    setStatus(undefined);
    const { response } = await browserApi()
      .DELETE('/api/v1/auth/sessions/{id}', {
        params: { path: { id: session.id }, header: await csrfHeader() },
      })
      .catch(() => ({ response: undefined }));
    setBusy(false);
    if (response?.ok) {
      setSessions((list) => list.filter((s) => s.id !== session.id));
      setStatus({ kind: 'ok', text: tr('sessions.ended', { device: session.device }) });
    } else {
      setStatus({ kind: 'error', text: tr('settings.failed') });
    }
  }

  async function endOthers() {
    if (!window.confirm(tr('sessions.endOthersConfirm', { count: String(others.length) }))) return;
    setBusy(true);
    setStatus(undefined);
    const { response } = await browserApi()
      .POST('/api/v1/auth/sessions/end-others', { params: { header: await csrfHeader() } })
      .catch(() => ({ response: undefined }));
    setBusy(false);
    if (response?.ok) {
      setSessions((list) => list.filter((s) => s.current));
      setStatus({ kind: 'ok', text: tr('sessions.endedOthers') });
    } else {
      setStatus({ kind: 'error', text: tr('settings.failed') });
    }
  }

  return (
    <section className="ls-card ls-settings-card" aria-labelledby="ls-sessions">
      <h2 id="ls-sessions">{tr('sessions.title')}</h2>
      <p className="ls-field-hint">{tr('sessions.hint')}</p>
      <ul className="ls-overview-list" role="list">
        {sessions.map((session) => (
          <li key={session.id} className="ls-session">
            <span className="ls-session-about">
              <strong>{session.device}</strong>
              {session.current && (
                <span className="ls-status ls-status--done">{tr('sessions.current')}</span>
              )}
              <span className="ls-meta">
                {tr('sessions.times', {
                  since: date.format(new Date(session.signed_in_at)),
                  used: date.format(new Date(session.last_used_at)),
                })}
              </span>
            </span>
            {!session.current && (
              <button
                type="button"
                className="ls-button ls-button--secondary"
                disabled={busy}
                onClick={() => void end(session)}
              >
                {tr('sessions.end')}
              </button>
            )}
          </li>
        ))}
      </ul>
      {others.length > 1 && (
        <button
          type="button"
          className="ls-button ls-button--danger"
          disabled={busy}
          onClick={() => void endOthers()}
        >
          {tr('sessions.endOthers')}
        </button>
      )}
      <p
        className={status?.kind === 'error' ? 'ls-form-error' : 'ls-settings-status'}
        role="status"
      >
        {status?.text}
      </p>
    </section>
  );
}
