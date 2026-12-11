// The check for new releases (#105), in Settings → Server: off until an
// admin turns it on, because it is the one request the instance sends on
// its own to another site. The card says what it contacts and what the
// last check found.
import { useState, type SubmitEvent } from 'react';

import { saveSetting } from '../../api/browser';
import type { components } from '../../api/schema';
import { t, type Language, type MessageKey } from '../../i18n';
import { dateTimeFormat } from '../../lib/format';
import { StatusLine, type Status } from './StatusLine';

type UpdateStatus = components['schemas']['UpdateStatus'];

interface Props {
  lang: Language;
  initial: UpdateStatus;
}

export function UpdateCheck({ lang, initial }: Props) {
  const tr = (key: MessageKey, values?: Record<string, string>) => t(lang, key, values);
  const [enabled, setEnabled] = useState(initial.enabled);
  const [saved, setSaved] = useState(initial.enabled);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<Status>();

  async function save(event: SubmitEvent) {
    event.preventDefault();
    setBusy(true);
    setStatus(undefined);
    const error = await saveSetting('updates.check', enabled);
    setBusy(false);
    if (error !== undefined) {
      setStatus({ kind: 'error', text: error || tr('settings.failed') });
      return;
    }
    setSaved(enabled);
    setStatus({ kind: 'ok', text: tr(enabled ? 'updates.savedOn' : 'updates.savedOff') });
  }

  // What the last check found, while the saved setting is on.
  let result: string | undefined;
  if (saved && initial.enabled) {
    if (initial.available) {
      result = tr('updates.available', { version: initial.available.version });
    } else if (initial.checked_at) {
      result = tr('updates.upToDate', {
        version: initial.current,
        time: dateTimeFormat(lang).format(new Date(initial.checked_at)),
      });
    } else if (!initial.error) {
      result = tr('updates.pending');
    }
  }

  return (
    <form className="ls-card ls-settings-card ls-form" onSubmit={(e) => void save(e)}>
      <h2>{tr('updates.title')}</h2>
      <label className="ls-check">
        <input type="checkbox" checked={enabled} onChange={(e) => setEnabled(e.target.checked)} />
        <span>{tr('updates.label')}</span>
      </label>
      <p className="ls-field-hint">{tr('updates.hint', { source: initial.source })}</p>
      {result && <p className="ls-field-hint">{result}</p>}
      {saved && initial.enabled && initial.error && (
        <p className="ls-form-error">{tr('updates.failed', { error: initial.error })}</p>
      )}
      <StatusLine status={status} />
      <div className="ls-settings-actions">
        <button
          type="submit"
          className="ls-button ls-button--primary"
          disabled={busy || enabled === saved}
        >
          {tr('settings.save')}
        </button>
      </div>
    </form>
  );
}
