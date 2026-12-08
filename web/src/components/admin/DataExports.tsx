// Data exports (#91): everything a user put into Leafshutter as one ZIP.
// In the profile for the user's own data; under Users for an admin, for any
// user. The worker builds it; this card follows its progress and offers the
// download while it lasts.
import { useEffect, useState } from 'react';

import { browserApi, csrfHeader } from '../../api/browser';
import type { components } from '../../api/schema';
import { t, type Language, type MessageKey } from '../../i18n';
import { dateTimeFormat, formatBytes } from '../../lib/format';
import { StatusLine, type Status } from './StatusLine';

type DataExport = components['schemas']['DataExport'];

export type { DataExport };

interface Props {
  lang: Language;
  /** The exports there are. */
  initial: DataExport[];
  /** An admin's card for another user: their ID and name. */
  user?: { id: string; name: string };
}

const POLL_MS = 3000;

export function DataExports({ lang, initial, user }: Props) {
  const tr = (k: MessageKey, values?: Record<string, string>) => t(lang, k, values);
  const [exports, setExports] = useState(initial);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<Status>();
  const date = dateTimeFormat(lang);
  const latest = exports[0];
  const building = latest?.state === 'building';

  async function load() {
    const api = browserApi();
    const { data } = await (
      user
        ? api.GET('/api/v1/admin/users/{id}/exports', { params: { path: { id: user.id } } })
        : api.GET('/api/v1/profile/exports')
    ).catch(() => ({ data: undefined }));
    if (data) setExports(data);
  }

  useEffect(() => {
    if (!building) return;
    const timer = window.setInterval(() => void load(), POLL_MS);
    return () => window.clearInterval(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [building, user?.id]);

  async function request() {
    setBusy(true);
    setStatus(undefined);
    const api = browserApi();
    const header = await csrfHeader();
    const { data, error } = await (
      user
        ? api.POST('/api/v1/admin/users/{id}/exports', {
            params: { path: { id: user.id }, header },
          })
        : api.POST('/api/v1/profile/exports', { params: { header } })
    ).catch(() => ({ data: undefined, error: undefined }));
    setBusy(false);
    if (!data) {
      setStatus({ kind: 'error', text: error?.message || tr('settings.failed') });
      return;
    }
    setExports((list) => [data, ...list.filter((e) => e.id !== data.id)]);
    setStatus({ kind: 'ok', text: tr('exports.started') });
  }

  const title = user ? tr('exports.titleFor', { name: user.name }) : tr('exports.title');

  return (
    <section className="ls-card ls-settings-card" id="exports" aria-labelledby="ls-exports">
      <h2 id="ls-exports">{title}</h2>
      <p className="ls-field-hint">{tr('exports.hint')}</p>
      {latest && (
        <div className="ls-export" aria-live="polite">
          {latest.state === 'building' && (
            <>
              <p>{tr('exports.building')}</p>
              <progress max={1} value={latest.progress} />
            </>
          )}
          {latest.state === 'ready' && latest.download && (
            <>
              <p>
                {tr('exports.ready', {
                  items: String(latest.items),
                  size: formatBytes(latest.byte_size ?? 0, lang),
                })}
                {latest.expires_at && (
                  <> {tr('exports.until', { date: date.format(new Date(latest.expires_at)) })}</>
                )}
              </p>
              {!user && latest.by_admin && latest.requested_by && (
                <p className="ls-field-hint">
                  {tr('exports.byAdmin', { name: latest.requested_by })}
                </p>
              )}
              <a className="ls-button ls-button--primary" href={latest.download} download>
                {tr('exports.download')}
              </a>
            </>
          )}
          {latest.state === 'failed' && <p className="ls-form-error">{tr('exports.failed')}</p>}
        </div>
      )}
      <div className="ls-admin-actions">
        <button
          type="button"
          className="ls-button ls-button--secondary"
          disabled={busy || building}
          onClick={() => void request()}
        >
          {latest ? tr('exports.again') : tr('exports.start')}
        </button>
      </div>
      <StatusLine status={status} />
    </section>
  );
}
