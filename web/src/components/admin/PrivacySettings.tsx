// Privacy settings: which metadata visitors see unless an album chooses its
// own, what the uploader removes from originals by default, and the
// protection against scripts: the bot check and request limits, and which
// counters visitors see.
import { useState, type SubmitEvent } from 'react';

import { useLeaveWarning } from '../../admin/draft';
import type { Field, Removal } from '../../admin/metadata';
import { saveSetting } from '../../api/browser';
import { t, type Language, type MessageKey } from '../../i18n';
import { FieldChoices, RemovalChoices } from './MetadataChoices';
import { StatusLine, type Status } from './StatusLine';

/** The setting `rate_limits`, requests per visitor address. */
export interface RateLimits {
  api_per_minute: number;
  search_per_minute: number;
  sign_in_per_15_minutes: number;
  downloads_per_hour: number;
  check_per_minute: number;
  album_password_per_15_minutes: number;
  removal_requests_per_hour: number;
}

export interface PrivacyValues {
  'privacy.metadata_shown': Field[];
  'privacy.remove_metadata_on_upload': Removal[];
  'search_engines.default': boolean;
  'search_engines.google': boolean;
  'search_engines.bing': boolean;
  'search_engines.block_ai': boolean;
  'bot_check.enabled': boolean;
  'bot_check.hours': number;
  'counts.public_views': boolean;
  'counts.public_downloads': boolean;
  'counts.public_shares': boolean;
  'counts.sources': boolean;
  'counts.sources_months': number;
  'removal_requests.album_owners': boolean;
  'removal_requests.retention_days': number;
  rate_limits: RateLimits;
}

const LIMITS: (keyof RateLimits)[] = [
  'api_per_minute',
  'search_per_minute',
  'sign_in_per_15_minutes',
  'downloads_per_hour',
  'check_per_minute',
  'album_password_per_15_minutes',
  'removal_requests_per_hour',
];

type Key = keyof PrivacyValues;

interface Props {
  lang: Language;
  initial: PrivacyValues;
}

const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);

export function PrivacySettings({ lang, initial }: Props) {
  const tr = (key: MessageKey, values?: Record<string, string>) => t(lang, key, values);
  const [values, setValues] = useState(initial);
  const [saved, setSaved] = useState(initial);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<Status>();
  const changed = (Object.keys(values) as Key[]).filter((k) => !same(values[k], saved[k]));
  useLeaveWarning(changed.length > 0);

  async function save(event: SubmitEvent) {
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
      <section className="ls-card ls-settings-card">
        <h2>{tr('privacy.engines.title')}</h2>
        <p className="ls-field-hint">{tr('privacy.engines.hint')}</p>
        {(
          [
            'search_engines.default',
            'search_engines.google',
            'search_engines.bing',
            'search_engines.block_ai',
          ] as const
        ).map((key) => (
          <label key={key} className="ls-check">
            <input
              type="checkbox"
              checked={values[key]}
              onChange={(e) => setValues((s) => ({ ...s, [key]: e.target.checked }))}
            />
            <span>
              {tr(`privacy.engines.${key}`)}
              <small className="ls-field-hint">{tr(`privacy.engines.${key}.hint`)}</small>
            </span>
          </label>
        ))}
      </section>
      <section className="ls-card ls-settings-card">
        <h2>{tr('privacy.check.title')}</h2>
        <p className="ls-field-hint">{tr('privacy.check.hint')}</p>
        <label className="ls-check">
          <input
            type="checkbox"
            checked={values['bot_check.enabled']}
            onChange={(e) => setValues((s) => ({ ...s, 'bot_check.enabled': e.target.checked }))}
          />
          <span>
            {tr('privacy.check.enabled')}
            <small className="ls-field-hint">{tr('privacy.check.enabledHint')}</small>
          </span>
        </label>
        <label className="ls-field">
          <span className="ls-field-label">{tr('privacy.check.hours')}</span>
          <input
            type="number"
            min={1}
            max={720}
            value={values['bot_check.hours']}
            onChange={(e) =>
              setValues((s) => ({ ...s, 'bot_check.hours': Number(e.target.value) }))
            }
          />
        </label>
      </section>
      <section className="ls-card ls-settings-card">
        <h2>{tr('privacy.counts.title')}</h2>
        <p className="ls-field-hint">{tr('privacy.counts.hint')}</p>
        {(['counts.public_views', 'counts.public_downloads', 'counts.public_shares'] as const).map(
          (key) => (
            <label key={key} className="ls-check">
              <input
                type="checkbox"
                checked={values[key]}
                onChange={(e) => setValues((s) => ({ ...s, [key]: e.target.checked }))}
              />
              <span>{tr(`privacy.${key}`)}</span>
            </label>
          ),
        )}
        <label className="ls-check">
          <input
            type="checkbox"
            checked={values['counts.sources']}
            onChange={(e) => setValues((s) => ({ ...s, 'counts.sources': e.target.checked }))}
          />
          <span>
            {tr('privacy.counts.sources')}
            <small className="ls-field-hint">{tr('privacy.counts.sourcesHint')}</small>
          </span>
        </label>
        <label className="ls-field">
          <span className="ls-field-label">{tr('privacy.counts.sourcesMonths')}</span>
          <input
            type="number"
            min={0}
            max={1200}
            value={values['counts.sources_months']}
            onChange={(e) =>
              setValues((s) => ({ ...s, 'counts.sources_months': Number(e.target.value) }))
            }
          />
          <span className="ls-field-hint">{tr('privacy.counts.sourcesMonthsHint')}</span>
        </label>
      </section>
      <section className="ls-card ls-settings-card">
        <h2>{tr('privacy.removals.title')}</h2>
        <p className="ls-field-hint">{tr('privacy.removals.hint')}</p>
        <label className="ls-check">
          <input
            type="checkbox"
            checked={values['removal_requests.album_owners']}
            onChange={(e) =>
              setValues((s) => ({ ...s, 'removal_requests.album_owners': e.target.checked }))
            }
          />
          <span>
            {tr('privacy.removals.owners')}
            <small className="ls-field-hint">{tr('privacy.removals.ownersHint')}</small>
          </span>
        </label>
        <label className="ls-field">
          <span className="ls-field-label">{tr('privacy.removals.retention')}</span>
          <input
            type="number"
            min={1}
            max={3650}
            value={values['removal_requests.retention_days']}
            onChange={(e) =>
              setValues((s) => ({
                ...s,
                'removal_requests.retention_days': Number(e.target.value),
              }))
            }
          />
          <span className="ls-field-hint">{tr('privacy.removals.retentionHint')}</span>
        </label>
      </section>
      <section className="ls-card ls-settings-card">
        <h2>{tr('privacy.limits.title')}</h2>
        <p className="ls-field-hint">{tr('privacy.limits.hint')}</p>
        <div className="ls-settings-grid">
          {LIMITS.map((key) => (
            <label key={key} className="ls-field">
              <span className="ls-field-label">{tr(`privacy.limits.${key}`)}</span>
              <input
                type="number"
                min={1}
                max={100000}
                value={values.rate_limits[key]}
                onChange={(e) =>
                  setValues((s) => ({
                    ...s,
                    rate_limits: { ...s.rate_limits, [key]: Number(e.target.value) },
                  }))
                }
              />
            </label>
          ))}
        </div>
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
