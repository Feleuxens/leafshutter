// Regenerating derivatives (#44), for admins: after sizes, quality or
// copyright changed, existing photos catch up. Starts a run for the whole
// site or one album, and shows how far recent runs are while they work.
import { useEffect, useState } from 'react';

import { browserApi, csrfHeader } from '../../api/browser';
import type { components } from '../../api/schema';
import { t, type Language, type MessageKey } from '../../i18n';
import { dateTimeFormat } from '../../lib/format';
import { StatusLine, type Status } from './StatusLine';

type Run = components['schemas']['Regeneration'];

interface Props {
  lang: Language;
  initial: Run[];
  /** Regenerate this album (short ID) and the albums in it; without it,
   * the whole site. */
  album?: string;
}

export function RegenerationPanel({ lang, initial, album }: Props) {
  const tr = (k: MessageKey, values?: Record<string, string>) => t(lang, k, values);
  const [runs, setRuns] = useState(initial);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<Status>();
  const date = dateTimeFormat(lang);
  const shown = album ? runs.filter((r) => r.scope === 'album' && r.album === album) : runs;
  const working = shown.some((r) => !r.finished);

  // While a run works, look again every few seconds.
  useEffect(() => {
    if (!working) return;
    const timer = window.setInterval(() => {
      void browserApi()
        .GET('/api/v1/admin/regenerations')
        .then(({ data }) => data && setRuns(data))
        .catch(() => undefined);
    }, 5000);
    return () => window.clearInterval(timer);
  }, [working]);

  async function start() {
    if (!window.confirm(tr(album ? 'regenerate.albumConfirm' : 'regenerate.allConfirm'))) return;
    setBusy(true);
    setStatus(undefined);
    const { data } = await browserApi()
      .POST('/api/v1/admin/regenerations', {
        params: { header: await csrfHeader() },
        body: album ? { scope: 'album', id: album } : { scope: 'instance' },
      })
      .catch(() => ({ data: undefined }));
    setBusy(false);
    if (!data) {
      setStatus({ kind: 'error', text: tr('settings.failed') });
      return;
    }
    setRuns((list) => [data, ...list]);
    setStatus({
      kind: 'ok',
      text:
        data.total === 0
          ? tr('regenerate.nothing')
          : tr('regenerate.queued', { count: String(data.total) }),
    });
  }

  const what = (run: Run) =>
    run.scope === 'instance'
      ? tr('regenerate.scope.instance')
      : run.scope === 'album'
        ? tr('regenerate.scope.album', { title: run.album_title ?? '—' })
        : tr('regenerate.scope.photo', { id: run.photo ?? '—' });

  return (
    <section className="ls-card ls-settings-card" aria-labelledby="ls-regenerate">
      <h2 id="ls-regenerate">{tr('regenerate.title')}</h2>
      <p className="ls-field-hint">{tr(album ? 'regenerate.albumHint' : 'regenerate.hint')}</p>
      <div className="ls-settings-actions">
        <button
          type="button"
          className="ls-button ls-button--secondary"
          disabled={busy}
          onClick={() => void start()}
        >
          {tr(album ? 'regenerate.album' : 'regenerate.all')}
        </button>
      </div>
      <StatusLine status={status} />
      {shown.length > 0 && (
        <ul className="ls-overview-list" role="list">
          {shown.map((run) => (
            <li key={run.id} className="ls-session">
              <span className="ls-session-about">
                <strong>{what(run)}</strong>
                <span className="ls-meta">
                  {date.format(new Date(run.started_at))} ·{' '}
                  {run.finished
                    ? tr('regenerate.finished', { done: String(run.done) })
                    : tr('regenerate.progress', {
                        done: String(run.done),
                        total: String(run.total),
                      })}
                  {run.failed > 0 && ` · ${tr('regenerate.failed', { count: String(run.failed) })}`}
                </span>
                {!run.finished && run.total > 0 && (
                  <progress
                    className="ls-run-progress"
                    max={run.total}
                    value={run.done}
                    aria-label={what(run)}
                  />
                )}
              </span>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
