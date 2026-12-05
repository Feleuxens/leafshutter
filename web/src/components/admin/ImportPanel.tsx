// Settings → Import: check the Chevereto instance the worker is set up for,
// then start, pause, resume and stop the import, and follow it. The worker
// does the work, so closing this page changes nothing; the page refreshes
// itself while something happens.
import { useEffect, useState } from 'react';

import { browserApi, csrfHeader } from '../../api/browser';
import type { components } from '../../api/schema';
import { t, type Language, type MessageKey } from '../../i18n';
import { formatDuration } from '../../lib/format';
import { StatusLine, type Status } from './StatusLine';

type Import = components['schemas']['ImportStatus'];
type Action = 'check' | 'start' | 'pause' | 'resume' | 'stop';

interface Props {
  lang: Language;
  initial: Import | null;
}

/** States in which the worker is busy, so the page keeps refreshing. */
const ACTIVE = ['checking', 'running', 'copied', 'paused'];

/** The actions each state offers. */
const ACTIONS: Record<string, Action[]> = {
  none: ['check'],
  checking: ['stop'],
  ready: ['start', 'check'],
  blocked: ['check'],
  running: ['pause', 'stop'],
  paused: ['resume', 'stop'],
  copied: ['pause'],
  finished: ['check'],
  stopped: ['check'],
  failed: ['check'],
};

export function ImportPanel({ lang, initial }: Props) {
  const tr = (k: MessageKey, values?: Record<string, string>) => t(lang, k, values);
  const [run, setRun] = useState(initial);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<Status>();
  const state = run?.state ?? 'none';

  useEffect(() => {
    if (!ACTIVE.includes(state)) return;
    const timer = window.setInterval(async () => {
      const { data } = await browserApi()
        .GET('/api/v1/admin/import')
        .catch(() => ({ data: undefined }));
      if (data !== undefined) setRun(data);
    }, 3000);
    return () => window.clearInterval(timer);
  }, [state]);

  async function act(action: Action) {
    if (action === 'stop' && !window.confirm(tr('import.stopConfirm'))) return;
    setBusy(true);
    setStatus(undefined);
    const path = `/api/v1/admin/import/${action}` as const;
    const { data, error } = await browserApi()
      .POST(path, { params: { header: await csrfHeader() } })
      .catch(() => ({ data: undefined, error: undefined }));
    setBusy(false);
    if (!data) {
      setStatus({ kind: 'error', text: error?.message || tr('settings.failed') });
      return;
    }
    setRun(data);
  }

  const seconds = (value: number | null | undefined) =>
    value == null ? '—' : formatDuration(value);
  const average = (value: number | null | undefined) =>
    value == null
      ? '—'
      : `${new Intl.NumberFormat(lang, { maximumFractionDigits: 1 }).format(value)} s`;

  const photos = run?.photos;
  const videos = run?.videos;
  const toImport = run ? Math.max(run.items_total - run.items_already, 0) : 0;
  const copied = (photos?.copied ?? 0) + (videos?.copied ?? 0);
  const done = (photos?.processed ?? 0) + (videos?.encoded ?? 0);
  const share = toImport > 0 ? Math.min(done / toImport, 1) : 0;

  const tiles: [MessageKey, string][] = run?.started_at
    ? [
        ['import.stat.time', seconds(run.active_seconds)],
        ['import.stat.left', seconds(run.remaining_seconds)],
        ['import.stat.copied', `${copied} / ${toImport}`],
        ['import.stat.photosDone', `${photos?.processed ?? 0} / ${photos?.copied ?? 0}`],
        ['import.stat.photoTime', seconds(photos?.processing_seconds)],
        ['import.stat.photoAverage', average(photos?.average_seconds)],
        ['import.stat.videosDone', `${videos?.encoded ?? 0} / ${videos?.copied ?? 0}`],
        [
          'import.stat.videoTime',
          seconds((videos?.processing_seconds ?? 0) + (videos?.encoding_seconds ?? 0)),
        ],
      ]
    : [];

  return (
    <div className="ls-overview">
      <section className="ls-card ls-overview-card" aria-labelledby="import-state">
        <h2 id="import-state">{tr('import.title')}</h2>
        <p>
          <span
            className={`ls-status ${
              state === 'failed' || state === 'blocked'
                ? 'ls-status--error'
                : state === 'finished' || state === 'ready'
                  ? 'ls-status--done'
                  : 'ls-status--processing'
            }`}
          >
            {tr(`import.state.${state}` as MessageKey)}
          </span>
        </p>
        <p className="ls-field-hint">{tr(`import.hint.${state}` as MessageKey)}</p>
        {run?.error && <code className="ls-overview-error">{run.error}</code>}
        {run?.started_at && toImport > 0 && (
          <div
            className="ls-progress"
            role="progressbar"
            aria-label={tr('import.progress')}
            aria-valuemin={0}
            aria-valuemax={100}
            aria-valuenow={Math.round(share * 100)}
          >
            <span style={{ width: `${Math.round(share * 100)}%` }} />
          </div>
        )}
        <div className="ls-admin-actions">
          {(ACTIONS[state] ?? ['check']).map((action, index) => (
            <button
              key={action}
              type="button"
              className={`ls-button ${index === 0 ? 'ls-button--primary' : 'ls-button--secondary'}`}
              disabled={busy}
              onClick={() => void act(action)}
            >
              {tr(`import.action.${action}` as MessageKey)}
            </button>
          ))}
        </div>
        <StatusLine status={status} />
      </section>

      {tiles.length > 0 && (
        <dl className="ls-overview-stats">
          {tiles.map(([label, value]) => (
            <div key={label} className="ls-card ls-overview-stat">
              <dt>{tr(label)}</dt>
              <dd>{value}</dd>
            </div>
          ))}
        </dl>
      )}

      {run && (run.skipped.length > 0 || run.failed.length > 0 || run.processing_failed > 0) && (
        <section className="ls-card ls-overview-card" aria-labelledby="import-issues">
          <h2 id="import-issues">{tr('import.issues')}</h2>
          {run.processing_failed > 0 && (
            <p className="ls-field-hint">
              {tr('import.processingFailed', { count: String(run.processing_failed) })}
            </p>
          )}
          <ul className="ls-overview-list" role="list">
            {[...run.failed, ...run.skipped].map((issue) => (
              <li key={`${issue.id}-${issue.reason}`} className="ls-overview-failed">
                <span className="ls-overview-job">
                  {issue.name} <span className="ls-meta">#{issue.id}</span>
                </span>
                <code className="ls-overview-error">{issue.reason}</code>
              </li>
            ))}
          </ul>
        </section>
      )}

      {run && run.started_at && run.unlisted.length > 0 && (
        <section className="ls-card ls-overview-card" aria-labelledby="import-unlisted">
          <h2 id="import-unlisted">{tr('import.unlisted')}</h2>
          <p className="ls-field-hint">{tr('import.unlistedHint')}</p>
          <ul className="ls-overview-list" role="list">
            {run.unlisted.map((album) => (
              <li key={album.path} className="ls-overview-failed">
                <span className="ls-overview-job">{album.title}</span>
                <a href={album.path}>
                  <code>{album.path}</code>
                </a>
              </li>
            ))}
          </ul>
        </section>
      )}

      {run?.report && (
        <section className="ls-card ls-overview-card">
          <details open={!run.started_at}>
            <summary>{tr('import.report')}</summary>
            <pre className="ls-import-report">{run.report}</pre>
          </details>
        </section>
      )}
    </div>
  );
}
