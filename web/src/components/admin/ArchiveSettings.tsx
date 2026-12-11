// Album archives (#57): the largest archive visitors may download at once,
// and how long built archives are kept after their last download.
import { useState, type SubmitEvent } from 'react';

import { saveSetting } from '../../api/browser';
import { t, type Language, type MessageKey } from '../../i18n';
import { StatusLine, type Status } from './StatusLine';

interface Values {
  maxMb: number;
  expiryHours: number;
}

interface Props {
  lang: Language;
  initial: Values;
}

export function ArchiveSettings({ lang, initial }: Props) {
  const tr = (k: MessageKey, values?: Record<string, string>) => t(lang, k, values);
  const [values, setValues] = useState(initial);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<Status>();

  async function save(event: SubmitEvent) {
    event.preventDefault();
    setBusy(true);
    setStatus(undefined);
    let error = await saveSetting('downloads.archive_max_mb', values.maxMb);
    if (error === undefined) {
      error = await saveSetting('downloads.archive_expiry_hours', values.expiryHours);
    }
    setBusy(false);
    setStatus(
      error === undefined
        ? { kind: 'ok', text: tr('archives.saved') }
        : { kind: 'error', text: error || tr('settings.failed') },
    );
  }

  return (
    <form className="ls-card ls-settings-card ls-form" onSubmit={(e) => void save(e)}>
      <h2>{tr('archives.title')}</h2>
      <p className="ls-field-hint">{tr('archives.hint')}</p>
      <div className="ls-settings-grid">
        <label className="ls-field">
          <span className="ls-field-label">{tr('archives.maxMb')}</span>
          <input
            type="number"
            min={10}
            max={1000000}
            value={values.maxMb}
            onChange={(e) => setValues((v) => ({ ...v, maxMb: Number(e.target.value) }))}
          />
          <span className="ls-field-hint">{tr('archives.maxMbHint')}</span>
        </label>
        <label className="ls-field">
          <span className="ls-field-label">{tr('archives.expiry')}</span>
          <input
            type="number"
            min={1}
            max={720}
            value={values.expiryHours}
            onChange={(e) => setValues((v) => ({ ...v, expiryHours: Number(e.target.value) }))}
          />
          <span className="ls-field-hint">{tr('archives.expiryHint')}</span>
        </label>
      </div>
      <StatusLine status={status} />
      <div className="ls-settings-actions">
        <button type="submit" className="ls-button ls-button--primary" disabled={busy}>
          {tr('archives.save')}
        </button>
      </div>
    </form>
  );
}
