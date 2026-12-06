// Privacy settings: which metadata visitors see unless an album chooses its
// own, what the uploader removes from originals by default, and the
// protection against scripts: the bot check and request limits.
import { useState, type FormEvent } from 'react';

import { useLeaveWarning } from '../../admin/draft';
import type { Field, Removal } from '../../admin/metadata';
import { saveSetting } from '../../api/browser';
import { t, type Language, type MessageKey } from '../../i18n';
import { FieldChoices, RemovalChoices } from './MetadataChoices';
import { StatusLine, type Status } from './StatusLine';

export interface PrivacyValues {
/** The setting `rate_limits`, requests per visitor address. */
export interface RateLimits {
  api_per_minute: number;
  search_per_minute: number;
  sign_in_per_15_minutes: number;
  downloads_per_hour: number;
  check_per_minute: number;
}

  'privacy.metadata_shown': Field[];
  'privacy.remove_metadata_on_upload': Removal[];
}

type Key = keyof PrivacyValues;

interface Props {
  lang: Language;
  initial: PrivacyValues;
}

const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);
const LIMITS: (keyof RateLimits)[] = [
  'api_per_minute',
  'search_per_minute',
  'sign_in_per_15_minutes',
  'downloads_per_hour',
  'check_per_minute',
];


export function PrivacySettings({ lang, initial }: Props) {
  const tr = (key: MessageKey, values?: Record<string, string>) => t(lang, key, values);
  const [values, setValues] = useState(initial);
  const [saved, setSaved] = useState(initial);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<Status>();
  const changed = (Object.keys(values) as Key[]).filter((k) => !same(values[k], saved[k]));
  useLeaveWarning(changed.length > 0);

  async function save(event: FormEvent) {
    event.preventDefault();
    setBusy(true);
    setStatus(undefined);
    for (const key of changed) {
      const error = await saveSetting(key, values[key]);
      if (error !== undefined) {
        setStatus({ kind: 'error', text: error || tr('settings.failed') });
        setBusy(false);
        return;
      }
      setSaved((s) => ({ ...s, [key]: values[key] }));
    }
    setStatus({ kind: 'ok', text: tr('site.saved') });
    setBusy(false);
  }

  return (
    <form className="ls-settings" onSubmit={(e) => void save(e)} noValidate>
      <section className="ls-card ls-settings-card">
        <h2>{tr('privacy.shown.title')}</h2>
        <p className="ls-field-hint">{tr('privacy.shown.hint')}</p>
        <FieldChoices
          lang={lang}
          label={tr('privacy.shown.label')}
          value={values['privacy.metadata_shown']}
          onChange={(v) => setValues((s) => ({ ...s, 'privacy.metadata_shown': v }))}
        />
      </section>
      <section className="ls-card ls-settings-card">
        <h2>{tr('privacy.upload.title')}</h2>
        <p className="ls-field-hint">{tr('privacy.upload.hint')}</p>
        <RemovalChoices
          lang={lang}
          label={tr('privacy.upload.label')}
          value={values['privacy.remove_metadata_on_upload']}
          onChange={(v) => setValues((s) => ({ ...s, 'privacy.remove_metadata_on_upload': v }))}
        />
      </section>
      <StatusLine status={status} />
      <div className="ls-settings-actions">
        <span className="ls-settings-dirty" aria-live="polite">
          {changed.length > 0 ? tr('settings.unsaved') : ''}
        </span>
        <button
          type="submit"
          className="ls-button ls-button--primary"
          disabled={busy || changed.length === 0}
        >
          {busy ? tr('settings.saving') : tr('settings.save')}
        </button>
      </div>
    </form>
  );
}
