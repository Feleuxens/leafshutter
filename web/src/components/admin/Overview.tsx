// The first screen after sign-in: counts, whether everything is processed,
// what failed (with retry and discard), and the recently changed albums.
// While jobs run or wait, it refreshes itself every few seconds.
import { useEffect, useState } from 'react';

import { jobKindLabel } from '../../admin/jobs';
import { browserApi, csrfHeader } from '../../api/browser';
import type { components } from '../../api/schema';
import { t, type Language, type MessageKey } from '../../i18n';
import { dateTimeFormat, formatBytes } from '../../lib/format';
import { StatusLine, type Status } from './StatusLine';

type Data = components['schemas']['Overview'];
type Job = components['schemas']['JobEntry'];

interface Props {
  lang: Language;
  initial: Data;
}

const REFRESH_MS = 4000;

export function Overview({ lang, initial }: Props) {
  const tr = (k: MessageKey, values?: Record<string, string>) => t(lang, k, values);
  const [data, setData] = useState(initial);
  const [busy, setBusy] = useState<string>();
  const [status, setStatus] = useState<Status>();
  const number = new Intl.NumberFormat(lang);
  const date = dateTimeFormat(lang);
  const active = data.running.length > 0 || data.waiting > 0;

  async function reload() {
    const { data: fresh } = await browserApi()
      .GET('/api/v1/admin/overview')
      .catch(() => ({ data: undefined }));
    if (fresh) setData(fresh);
  }

  useEffect(() => {
    if (!active) return;
    const timer = window.setInterval(() => {
      if (document.visibilityState === 'visible') void reload();
    }, REFRESH_MS);
    return () => window.clearInterval(timer);
  }, [active]);

  async function act(job: Job, action: 'retry' | 'discard') {
    if (action === 'discard' && !window.confirm(tr('overview.discardConfirm'))) return;
    setBusy(job.id);
    setStatus(undefined);
    const header = await csrfHeader();
    const params = { path: { id: job.id }, header };
    const { response } = await (
      action === 'retry'
        ? browserApi().POST('/api/v1/admin/jobs/{id}/retry', { params })
        : browserApi().DELETE('/api/v1/admin/jobs/{id}', { params })
    ).catch(() => ({ response: undefined }));
    setBusy(undefined);
    if (!response?.ok) {
      setStatus({ kind: 'error', text: tr('overview.actionFailed') });
      return;
    }
    setStatus({
      kind: 'ok',
      text: tr(action === 'retry' ? 'overview.retried' : 'overview.discarded'),
    });
    await reload();
  }

  const kind = (job: Job) => jobKindLabel(lang, job.kind);
  const subject = (job: Job) =>
    job.item ? (
      <a href={`/settings/albums/${job.item.album}`}>{job.item.name || job.item.id}</a>
    ) : (
      kind(job)
    );

  const stats: [MessageKey, string][] = [
    ['overview.albums', number.format(data.albums)],
    ['overview.photos', number.format(data.photos)],
    ['overview.videos', number.format(data.videos)],
    ['overview.storage', formatBytes(data.storage_bytes, lang)],
  ];

  return (
    <div className="ls-overview">
      <dl className="ls-overview-stats">
        {stats.map(([label, value]) => (
          <div key={label} className="ls-card ls-overview-stat">
            <dt>{tr(label)}</dt>
            <dd>{value}</dd>
          </div>
        ))}
      </dl>

      <section className="ls-card ls-overview-card" aria-labelledby="overview-processing">
        <h2 id="overview-processing">{tr('overview.processing')}</h2>
        {!active ? (
          <p className="ls-field-hint">{tr('overview.allDone')}</p>
        ) : (
          <>
            <ul className="ls-overview-list" role="list">
              {data.running.map((job) => (
                <li key={job.id}>
                  <span className="ls-overview-job">
                    <span className="ls-status ls-status--processing">{kind(job)}</span>
                    <span>{subject(job)}</span>
                  </span>
                  <span
                    className="ls-progress"
                    role="progressbar"
                    aria-label={tr('overview.progress')}
                    aria-valuemin={0}
                    aria-valuemax={100}
                    aria-valuenow={Math.round((job.progress ?? 0) * 100)}
                  >
                    <span style={{ width: `${Math.round((job.progress ?? 0) * 100)}%` }} />
                  </span>
                </li>
              ))}
            </ul>
            {data.waiting > 0 && (
              <p className="ls-field-hint">
                {tr('overview.waiting', { count: number.format(data.waiting) })}
              </p>
            )}
          </>
        )}
      </section>

      {data.failed.length > 0 && (
        <section className="ls-card ls-overview-card" aria-labelledby="overview-failed">
          <h2 id="overview-failed">{tr('overview.failed')}</h2>
          <p className="ls-field-hint">{tr('overview.failedHint')}</p>
          <ul className="ls-overview-list" role="list">
            {data.failed.map((job) => (
              <li key={job.id} className="ls-overview-failed">
                <span className="ls-overview-job">
                  <span className="ls-status ls-status--error">{kind(job)}</span>
                  <span>{subject(job)}</span>
                  <span className="ls-meta">{date.format(new Date(job.at))}</span>
                </span>
                {job.error && <code className="ls-overview-error">{job.error}</code>}
                <span className="ls-admin-actions">
                  <button
                    type="button"
                    className="ls-button ls-button--secondary"
                    disabled={busy === job.id}
                    onClick={() => void act(job, 'retry')}
                  >
                    {tr('overview.retry')}
                  </button>
                  <button
                    type="button"
                    className="ls-button ls-button--danger"
                    disabled={busy === job.id}
                    onClick={() => void act(job, 'discard')}
                  >
                    {tr('overview.discard')}
                  </button>
                </span>
              </li>
            ))}
          </ul>
        </section>
      )}
      <StatusLine status={status} />

      <section className="ls-card ls-overview-card" aria-labelledby="overview-recent">
        <h2 id="overview-recent">{tr('overview.recent')}</h2>
        {data.recent_albums.length === 0 ? (
          <p className="ls-field-hint">
            {tr('overview.noAlbums')} <a href="/settings/albums/new">{tr('overview.newAlbum')}</a>
          </p>
        ) : (
          <ul className="ls-overview-list" role="list">
            {data.recent_albums.map((album) => (
              <li key={album.id} className="ls-overview-album">
                <a href={`/settings/albums/${album.id}`}>{album.title}</a>
                <span className="ls-meta">{date.format(new Date(album.changed_at))}</span>
              </li>
            ))}
          </ul>
        )}
      </section>
    </div>
  );
}
