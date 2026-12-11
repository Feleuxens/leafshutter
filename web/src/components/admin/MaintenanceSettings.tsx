// Maintenance mode (#106): visitors see a maintenance page with an optional
// message per language, while signed-in admins and editors go on working.
// `leafshutter maintenance on|off` switches it from the command line too.
import { useState, type SubmitEvent } from 'react';

import { saveSetting } from '../../api/browser';
import { messages, t, type Language, type MessageKey } from '../../i18n';
import { StatusLine, type Status } from './StatusLine';

export interface MaintenanceValues {
  'site.maintenance': boolean;
  'site.maintenance_message': Record<string, string>;
}

const LANGUAGES = Object.keys(messages) as Language[];

interface Props {
  lang: Language;
  initial: MaintenanceValues;
}

export function MaintenanceSettings({ lang, initial }: Props) {
  const tr = (k: MessageKey, values?: Record<string, string>) => t(lang, k, values);
  const [values, setValues] = useState(initial);
  const [saved, setSaved] = useState(initial);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<Status>();
  const [messageLang, setMessageLang] = useState<Language>(lang);

  async function save(event: SubmitEvent) {
    event.preventDefault();
    setBusy(true);
    setStatus(undefined);
    let error: string | undefined;
    // The message first, so visitors never see the page without it.
    for (const key of ['site.maintenance_message', 'site.maintenance'] as const) {
      if (JSON.stringify(values[key]) === JSON.stringify(saved[key])) continue;
      error = await saveSetting(key, values[key]);
      if (error !== undefined) break;
    }
    setBusy(false);
    if (error !== undefined) {
      setStatus({ kind: 'error', text: error || tr('settings.failed') });
      return;
    }
    setSaved(values);
    setStatus({
      kind: 'ok',
      text: tr(values['site.maintenance'] ? 'maintenance.savedOn' : 'maintenance.savedOff'),
    });
  }

  return (
    <form
      id="maintenance"
      className="ls-card ls-settings-card ls-form"
      onSubmit={(e) => void save(e)}
    >
      <h2>{tr('maintenance.settingsTitle')}</h2>
      <label className="ls-check">
        <input
          type="checkbox"
          checked={values['site.maintenance']}
          onChange={(e) => setValues((v) => ({ ...v, 'site.maintenance': e.target.checked }))}
        />
        <span>{tr('maintenance.label')}</span>
      </label>
      <p className="ls-field-hint">{tr('maintenance.hint')}</p>
      <div className="ls-tabs" role="tablist" aria-label={tr('maintenance.message')}>
        {LANGUAGES.map((l) => (
          <button
            key={l}
            type="button"
            role="tab"
            aria-selected={messageLang === l}
            className="ls-tab"
            onClick={() => setMessageLang(l)}
          >
            {tr(`site.language.${l}` as MessageKey)}
          </button>
        ))}
      </div>
      <label className="ls-field" role="tabpanel">
        <span className="ls-field-label">{tr('maintenance.message')}</span>
        <textarea
          value={values['site.maintenance_message'][messageLang] ?? ''}
          rows={3}
          maxLength={1000}
          placeholder={t(messageLang, 'maintenance.text')}
          onChange={(e) =>
            setValues((v) => ({
              ...v,
              'site.maintenance_message': {
                ...v['site.maintenance_message'],
                [messageLang]: e.target.value,
              },
            }))
          }
        />
        <span className="ls-field-hint">{tr('maintenance.messageHint')}</span>
      </label>
      <StatusLine status={status} />
      <div className="ls-settings-actions">
        <button type="submit" className="ls-button ls-button--primary" disabled={busy}>
          {tr('settings.save')}
        </button>
      </div>
    </form>
  );
}
