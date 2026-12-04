// The trash: what was deleted, where it comes back to, and when it goes for
// good. Restore or delete one or a selection; empty everything at once.
import { useState } from 'react';

import { browserApi, csrfHeader } from '../../api/browser';
import type { components } from '../../api/schema';
import { t, type Language, type MessageKey } from '../../i18n';

type Entry = components['schemas']['TrashEntry'];
type Result = components['schemas']['TrashBatchResult'];

interface Props {
  lang: Language;
  entries: Entry[];
}

const key = (e: Entry) => `${e.kind}:${e.id}`;

export function TrashList({ lang, entries: initial }: Props) {
  const tr = (k: MessageKey, values?: Record<string, string>) => t(lang, k, values);
  const [entries, setEntries] = useState(initial);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<{ kind: 'ok' | 'error'; text: string }>();
  // The days left are counted from when the list was loaded.
  const [now] = useState(() => Date.now());
  const date = new Intl.DateTimeFormat(lang, { dateStyle: 'medium' });
  const days = new Intl.RelativeTimeFormat(lang, { numeric: 'auto' });

  const toggle = (k: string) =>
    setSelected((s) => {
      const next = new Set(s);
      if (next.has(k)) next.delete(k);
      else next.add(k);
      return next;
    });

  async function reload() {
    const { data } = await browserApi().GET('/api/v1/admin/trash');
    if (data) setEntries(data);
    setSelected(new Set());
  }

  async function run(action: 'restore' | 'delete' | 'empty', items: Entry[]) {
    if (action !== 'restore') {
      const message =
        action === 'empty'
          ? tr('trash.emptyConfirm', { count: String(entries.length) })
          : tr('trash.deleteConfirm', { count: String(items.length) });
      if (!window.confirm(message)) return;
    }
    setBusy(true);
    setStatus(undefined);
    const header = await csrfHeader();
    const body = { items: items.map((e) => ({ kind: e.kind, id: e.id })) };
    const api = browserApi();
    const { data } = await (
      action === 'restore'
        ? api.POST('/api/v1/admin/trash/restore', { params: { header }, body })
        : action === 'delete'
          ? api.POST('/api/v1/admin/trash/delete', { params: { header }, body })
          : api.POST('/api/v1/admin/trash/empty', { params: { header } })
    ).catch(() => ({ data: undefined as Result | undefined }));
    await reload();
    setBusy(false);
    if (!data) {
      setStatus({ kind: 'error', text: tr('settings.failed') });
    } else if (data.failed.length > 0) {
      const names = data.failed
        .map(
          (f) =>
            `${initial.concat(entries).find((e) => e.id === f.id)?.name ?? f.id}: ${f.message}`,
        )
        .join('; ');
      setStatus({ kind: 'error', text: tr('trash.someFailed', { names }) });
    } else {
      setStatus({
        kind: 'ok',
        text: tr(`trash.done.${action}` as MessageKey, { count: String(data.done.length) }),
      });
    }
  }

  const chosen = entries.filter((e) => selected.has(key(e)));
  const allChosen = entries.length > 0 && chosen.length === entries.length;

  return (
    <div className="ls-trash">
      <div className="ls-trash-bar">
        <span className="ls-trash-count">
          {chosen.length > 0
            ? tr('trash.selected', { count: String(chosen.length) })
            : tr('trash.count', { count: String(entries.length) })}
        </span>
        <button
          type="button"
          className="ls-button ls-button--secondary"
          disabled={busy || chosen.length === 0}
          onClick={() => void run('restore', chosen)}
        >
          {tr('trash.restore')}
        </button>
        <button
          type="button"
          className="ls-button ls-button--danger"
          disabled={busy || chosen.length === 0}
          onClick={() => void run('delete', chosen)}
        >
          {tr('trash.delete')}
        </button>
        <button
          type="button"
          className="ls-button ls-button--danger"
          disabled={busy || entries.length === 0}
          onClick={() => void run('empty', entries)}
        >
          {tr('trash.empty')}
        </button>
      </div>
      <p
        className={status?.kind === 'error' ? 'ls-form-error' : 'ls-settings-status'}
        role="status"
      >
        {status?.text}
      </p>
      {entries.length === 0 ? (
        <p className="ls-admin-lead">{tr('trash.nothing')}</p>
      ) : (
        <table className="ls-table">
          <thead>
            <tr>
              <th>
                <input
                  type="checkbox"
                  aria-label={tr('trash.selectAll')}
                  checked={allChosen}
                  onChange={() => setSelected(allChosen ? new Set() : new Set(entries.map(key)))}
                />
              </th>
              <th>{tr('trash.name')}</th>
              <th>{tr('trash.from')}</th>
              <th>{tr('trash.deleted')}</th>
              <th>{tr('trash.purged')}</th>
              <th>
                <span className="ls-visually-hidden">{tr('trash.restore')}</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {entries.map((e) => {
              const inDays = Math.ceil((new Date(e.purge_at).getTime() - now) / 86_400_000);
              return (
                <tr key={key(e)}>
                  <td>
                    <input
                      type="checkbox"
                      aria-label={e.name}
                      checked={selected.has(key(e))}
                      onChange={() => toggle(key(e))}
                    />
                  </td>
                  <td>
                    <span className="ls-trash-kind">
                      {tr(`trash.kind.${e.kind === 'album' ? 'album' : 'photo'}` as MessageKey)}
                    </span>
                    {e.name}
                  </td>
                  <td>{e.album ?? tr('trash.topLevel')}</td>
                  <td>{date.format(new Date(e.trashed_at))}</td>
                  <td title={date.format(new Date(e.purge_at))}>
                    {days.format(Math.max(inDays, 0), 'day')}
                  </td>
                  <td>
                    <button
                      type="button"
                      className="ls-button ls-button--secondary"
                      disabled={busy}
                      onClick={() => void run('restore', [e])}
                    >
                      {tr('trash.restoreOne')}
                    </button>
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      )}
    </div>
  );
}
