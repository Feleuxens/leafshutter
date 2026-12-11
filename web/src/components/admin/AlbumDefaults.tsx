// Defaults for album settings: albums follow them unless they choose for
// themselves in their own settings, and a changed default applies to those
// albums at once. The metadata and search engine defaults are under
// Privacy.
import { useState, type SubmitEvent } from 'react';

import { saveSetting } from '../../api/browser';
import { t, type Language, type MessageKey } from '../../i18n';
import { StatusLine, type Status } from './StatusLine';

export interface AlbumDefaultValues {
  'albums.sort_order': 'capture_asc' | 'capture_desc' | 'manual';
  'downloads.default': 'off' | 'web' | 'full';
  'downloads.archive_videos': boolean;
}

interface Props {
  lang: Language;
  initial: AlbumDefaultValues;
}

export function AlbumDefaults({ lang, initial }: Props) {
  const tr = (k: MessageKey, values?: Record<string, string>) => t(lang, k, values);
  const [values, setValues] = useState(initial);
  const [saved, setSaved] = useState(initial);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<Status>();
  const set = <K extends keyof AlbumDefaultValues>(key: K, value: AlbumDefaultValues[K]) =>
    setValues((v) => ({ ...v, [key]: value }));

  async function save(event: SubmitEvent) {
    event.preventDefault();
    setBusy(true);
    setStatus(undefined);
    let error: string | undefined;
    for (const key of Object.keys(values) as (keyof AlbumDefaultValues)[]) {
      if (values[key] === saved[key]) continue;
      error = await saveSetting(key, values[key]);
      if (error !== undefined) break;
    }
    setBusy(false);
    if (error !== undefined) {
      setStatus({ kind: 'error', text: error || tr('settings.failed') });
      return;
    }
    setSaved(values);
    setStatus({ kind: 'ok', text: tr('albumDefaults.saved') });
  }

  return (
    <form className="ls-card ls-settings-card ls-form" onSubmit={(e) => void save(e)}>
      <h2>{tr('albumDefaults.title')}</h2>
      <p className="ls-field-hint">{tr('albumDefaults.hint')}</p>
      <label className="ls-field">
        <span className="ls-field-label">{tr('settings.sortOrder')}</span>
        <select
          value={values['albums.sort_order']}
          onChange={(e) =>
            set('albums.sort_order', e.target.value as AlbumDefaultValues['albums.sort_order'])
          }
        >
          <option value="capture_asc">{tr('settings.sort.capture_asc')}</option>
          <option value="capture_desc">{tr('settings.sort.capture_desc')}</option>
          <option value="manual">{tr('settings.sort.manual')}</option>
        </select>
      </label>
      <label className="ls-field">
        <span className="ls-field-label">{tr('settings.downloads')}</span>
        <select
          value={values['downloads.default']}
          onChange={(e) =>
            set('downloads.default', e.target.value as AlbumDefaultValues['downloads.default'])
          }
        >
          <option value="off">{tr('settings.downloads.off')}</option>
          <option value="web">{tr('settings.downloads.web')}</option>
          <option value="full">{tr('settings.downloads.full')}</option>
        </select>
        <span className="ls-field-hint">{tr('albumDefaults.downloadsHint')}</span>
      </label>
      <label className="ls-field">
        <span className="ls-field-label">{tr('settings.archiveVideos')}</span>
        <select
          value={values['downloads.archive_videos'] ? 'yes' : 'no'}
          onChange={(e) => set('downloads.archive_videos', e.target.value === 'yes')}
        >
          <option value="yes">{tr('settings.archiveVideos.yes')}</option>
          <option value="no">{tr('settings.archiveVideos.no')}</option>
        </select>
        <span className="ls-field-hint">{tr('settings.archiveVideos.hint')}</span>
      </label>
      <StatusLine status={status} />
      <div className="ls-settings-actions">
        <button type="submit" className="ls-button ls-button--primary" disabled={busy}>
          {tr('albumDefaults.save')}
        </button>
      </div>
    </form>
  );
}
