// When downloads that take work are made (setting `downloads.prepare`): on a
// visitor's first request, right after upload, or every night at a time the
// admin picks, in the site's time zone.
import { useState, type SubmitEvent } from 'react';

import { saveSetting } from '../../api/browser';
import { t, type Language, type MessageKey } from '../../i18n';
import { StatusLine, type Status } from './StatusLine';

const MODES = ['on_request', 'after_upload', 'nightly'] as const;
type Mode = (typeof MODES)[number];

interface Values {
  mode: Mode;
  /** `HH:MM`. */
  time: string;
}

interface Props {
  lang: Language;
  initial: Values;
  /** The site's time zone, which the nightly time is in. */
  timeZone: string;
}

export function DownloadPreparation({ lang, initial, timeZone }: Props) {
  const tr = (k: MessageKey, values?: Record<string, string>) => t(lang, k, values);
  const [values, setValues] = useState(initial);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<Status>();

  async function save(event: SubmitEvent) {
    event.preventDefault();
    setBusy(true);
    setStatus(undefined);
    // The time first: switching to nightly then plans the run at the new time.
    let error = await saveSetting('downloads.prepare_time', values.time);
    if (error === undefined) {
      error = await saveSetting('downloads.prepare', values.mode);
    }
    setBusy(false);
    setStatus(
      error === undefined
        ? { kind: 'ok', text: tr('prepare.saved') }
        : { kind: 'error', text: error || tr('settings.failed') },
    );
  }

  return (
    <form className="ls-card ls-settings-card ls-form" onSubmit={(e) => void save(e)}>
      <h2>{tr('prepare.title')}</h2>
      <p className="ls-field-hint">{tr('prepare.hint')}</p>
      <div className="ls-level-choices" role="radiogroup" aria-label={tr('prepare.title')}>
        {MODES.map((mode) => (
          <label key={mode} className="ls-level-choice">
            <input
              type="radio"
              name="prepare"
              value={mode}
              checked={values.mode === mode}
              onChange={() => setValues((v) => ({ ...v, mode }))}
            />
            <span>
              <strong>{tr(`prepare.${mode}` as MessageKey)}</strong>
              <span>{tr(`prepare.${mode}.hint` as MessageKey)}</span>
            </span>
          </label>
        ))}
      </div>
      {values.mode === 'nightly' && (
        <label className="ls-field">
          <span className="ls-field-label">{tr('prepare.time')}</span>
          <input
            type="time"
            required
            value={values.time}
            onChange={(e) => setValues((v) => ({ ...v, time: e.target.value }))}
          />
          <span className="ls-field-hint">{tr('prepare.timeHint', { zone: timeZone })}</span>
        </label>
      )}
      <StatusLine status={status} />
      <div className="ls-settings-actions">
        <button type="submit" className="ls-button ls-button--primary" disabled={busy}>
          {tr('prepare.save')}
        </button>
      </div>
    </form>
  );
}
