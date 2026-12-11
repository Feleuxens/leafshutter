// The Server section: what the instance runs with. Worker limits set by an
// environment variable are shown read-only with the variable's name; the
// others are settings, applied by the worker within half a minute.
import { useState, type SubmitEvent } from 'react';

import { jobKindLabel } from '../../admin/jobs';
import { saveSetting } from '../../api/browser';
import type { components } from '../../api/schema';
import { t, type Language, type MessageKey } from '../../i18n';
import { dateTimeFormat, formatBytes } from '../../lib/format';
import { StatusLine, type Status } from './StatusLine';

type Info = components['schemas']['ServerInfo'];
type Value = components['schemas']['LimitValue'];

interface Props {
  lang: Language;
  initial: Info;
}

type Scalar = 'tool_timeout_seconds' | 'tool_memory_mib' | 'max_megapixels';
const SCALARS: { key: Scalar; setting: string }[] = [
  { key: 'tool_timeout_seconds', setting: 'worker.tool_timeout_seconds' },
  { key: 'tool_memory_mib', setting: 'worker.tool_memory_mib' },
  { key: 'max_megapixels', setting: 'worker.max_megapixels' },
];

export function ServerSettings({ lang, initial: info }: Props) {
  const tr = (key: MessageKey, values?: Record<string, string>) => t(lang, key, values);
  const limits = info.limits;
  const start = () => ({
    concurrency: Object.fromEntries(
      Object.entries(limits.concurrency).map(([k, v]) => [k, String(v.value)]),
    ) as Record<string, string>,
    ...(Object.fromEntries(SCALARS.map((s) => [s.key, String(limits[s.key].value)])) as Record<
      Scalar,
      string
    >),
  });
  const [values, setValues] = useState(start);
  const [saved, setSaved] = useState(start);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<Status>();
  const date = dateTimeFormat(lang);
  const dirty = JSON.stringify(values) !== JSON.stringify(saved);

  async function save(event: SubmitEvent) {
    event.preventDefault();
    setBusy(true);
    setStatus(undefined);
    // Only values the environment doesn't fix are stored.
    const concurrency = Object.fromEntries(
      Object.entries(values.concurrency)
        .filter(([kind]) => !limits.concurrency[kind]?.env)
        .map(([kind, v]) => [kind, Number(v)]),
    );
    let error = await saveSetting('worker.concurrency', concurrency);
    for (const scalar of SCALARS) {
      if (error !== undefined) break;
      if (limits[scalar.key].env || values[scalar.key] === saved[scalar.key]) continue;
      error = await saveSetting(scalar.setting, Number(values[scalar.key]));
    }
    setBusy(false);
    if (error !== undefined) {
      setStatus({ kind: 'error', text: error || tr('settings.failed') });
      return;
    }
    setSaved(values);
    setStatus({ kind: 'ok', text: tr('server.saved') });
  }

  // A value the environment fixes is shown as text: there is nothing to edit.
  const field = (label: string, value: Value, current: string, set: (v: string) => void) =>
    value.env ? (
      <div className="ls-field" key={label}>
        <span className="ls-field-label">{label}</span>
        <span className="ls-field-value">{String(value.value)}</span>
        <span className="ls-field-hint">{tr('server.fixedBy', { variable: value.env })}</span>
      </div>
    ) : (
      <label className="ls-field" key={label}>
        <span className="ls-field-label">{label}</span>
        <input
          value={current}
          inputMode="numeric"
          onChange={(e) => set(e.target.value.replace(/\D/g, ''))}
        />
        <span className="ls-field-hint">
          {tr('server.default', { value: String(value.default) })}
        </span>
      </label>
    );

  return (
    <form className="ls-settings" onSubmit={(e) => void save(e)} noValidate>
      <section className="ls-card ls-settings-card">
        <h2>{tr('server.about')}</h2>
        <dl className="ls-server-facts">
          <dt>{tr('server.version')}</dt>
          <dd>{info.version}</dd>
          <dt>{tr('server.address')}</dt>
          <dd>{info.public_url ?? tr('server.noAddress')}</dd>
          <dt>{tr('overview.storage')}</dt>
          <dd>{formatBytes(info.storage_bytes, lang)}</dd>
        </dl>
      </section>

      <section className="ls-card ls-settings-card">
        <h2>{tr('server.workers')}</h2>
        {info.workers.length === 0 ? (
          <p className="ls-form-error">{tr('server.noWorker')}</p>
        ) : (
          <ul className="ls-overview-list" role="list">
            {info.workers.map((w) => (
              <li key={w.id} className="ls-overview-album">
                <span>
                  <span
                    className={`ls-status ${w.running ? 'ls-status--done' : 'ls-status--error'}`}
                  >
                    {tr(w.running ? 'server.running' : 'server.stopped')}
                  </span>{' '}
                  {w.id} · {w.version}
                </span>
                <span className="ls-meta">
                  {tr('server.lastSeen', { time: date.format(new Date(w.seen_at)) })}
                </span>
              </li>
            ))}
          </ul>
        )}
      </section>

      <section className="ls-card ls-settings-card">
        <h2>{tr('server.limits')}</h2>
        <p className="ls-field-hint">
          {tr(info.from_worker ? 'server.limitsHint' : 'server.limitsNoWorker')}
        </p>
        <h3 className="ls-field-label">{tr('server.concurrency')}</h3>
        <div className="ls-settings-grid">
          {Object.entries(limits.concurrency).map(([kind, value]) =>
            field(jobKindLabel(lang, kind), value, values.concurrency[kind] ?? '', (v) =>
              setValues((s) => ({ ...s, concurrency: { ...s.concurrency, [kind]: v } })),
            ),
          )}
        </div>
        <h3 className="ls-field-label">{tr('server.tools')}</h3>
        <div className="ls-settings-grid">
          {SCALARS.map((s) =>
            field(tr(`server.${s.key}` as MessageKey), limits[s.key], values[s.key], (v) =>
              setValues((current) => ({ ...current, [s.key]: v })),
            ),
          )}
        </div>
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
