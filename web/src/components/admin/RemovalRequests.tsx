// Removal requests (#90): each open request with its photo, album and
// message, and the three ways to answer it: delete the photo for good, hide
// it, or dismiss the request. Closed requests are listed below until the
// retention period removes them.
import { useState } from 'react';

import { browserApi, csrfHeader } from '../../api/browser';
import type { components } from '../../api/schema';
import { t, type Language, type MessageKey } from '../../i18n';
import { StatusLine, type Status } from './StatusLine';
import { Thumb } from './Thumb';

type Request = components['schemas']['RemovalRequest'];
type Action = components['schemas']['RemovalActionKind'];

interface Props {
  lang: Language;
  open: Request[];
  closed: Request[];
}

export function RemovalRequests({ lang, open: initialOpen, closed: initialClosed }: Props) {
  const tr = (k: MessageKey, values?: Record<string, string>) => t(lang, k, values);
  const [open, setOpen] = useState(initialOpen);
  const [closed, setClosed] = useState(initialClosed);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<Status>();
  const date = new Intl.DateTimeFormat(lang, { dateStyle: 'medium', timeStyle: 'short' });

  async function act(request: Request, action: Action) {
    const confirm: Partial<Record<Action, MessageKey>> = {
      delete: 'removals.deleteConfirm',
      hide: 'removals.hideConfirm',
    };
    const question = confirm[action];
    if (question && !window.confirm(tr(question))) return;
    setBusy(true);
    setStatus(undefined);
    const { data, error } = await browserApi()
      .POST('/api/v1/admin/removal-requests/{id}', {
        params: { path: { id: request.id }, header: await csrfHeader() },
        body: { action },
      })
      .catch(() => ({ data: undefined, error: undefined }));
    setBusy(false);
    if (!data) {
      setStatus({
        kind: 'error',
        text: `${tr('settings.failed')} ${error?.message ?? ''}`.trim(),
      });
      return;
    }
    // Deleting or hiding closes every open request for the same photo.
    const same = (r: Request) =>
      r.id === request.id ||
      (action !== 'dismiss' && request.photo && r.photo?.id === request.photo.id);
    const done = open
      .filter(same)
      .map((r) => (r.id === data.id ? data : { ...r, ...closedLike(data) }));
    setOpen((list) => list.filter((r) => !same(r)));
    setClosed((list) => [...done, ...list]);
    setStatus({ kind: 'ok', text: tr(`removals.done.${action}`) });
  }

  return (
    <div className="ls-removals">
      <StatusLine status={status} />
      {open.length === 0 ? (
        <p className="ls-admin-lead">{tr('removals.none')}</p>
      ) : (
        <ul className="ls-removal-list" role="list">
          {open.map((request) => (
            <li key={request.id} className="ls-card ls-removal">
              <RequestBody request={request} lang={lang} date={date} />
              <div className="ls-settings-actions ls-removal-actions">
                <button
                  type="button"
                  className="ls-button ls-button--danger"
                  disabled={busy || !request.photo}
                  onClick={() => void act(request, 'delete')}
                >
                  {tr('removals.delete')}
                </button>
                <button
                  type="button"
                  className="ls-button ls-button--secondary"
                  disabled={busy || !request.photo || request.photo.hidden}
                  onClick={() => void act(request, 'hide')}
                >
                  {tr('removals.hide')}
                </button>
                <button
                  type="button"
                  className="ls-button ls-button--secondary"
                  disabled={busy}
                  onClick={() => void act(request, 'dismiss')}
                >
                  {tr('removals.dismiss')}
                </button>
              </div>
            </li>
          ))}
        </ul>
      )}
      {closed.length > 0 && (
        <section className="ls-removal-closed" aria-labelledby="removals-closed">
          <h2 id="removals-closed">{tr('removals.closed')}</h2>
          <p className="ls-field-hint">{tr('removals.closedHint')}</p>
          <ul className="ls-removal-list" role="list">
            {closed.map((request) => (
              <li key={request.id} className="ls-card ls-removal">
                <RequestBody request={request} lang={lang} date={date} />
                <p className="ls-meta">
                  {tr(`removals.status.${request.status}`)}
                  {request.closed_at && ` · ${date.format(new Date(request.closed_at))}`}
                  {request.closed_by && ` · ${request.closed_by}`}
                </p>
              </li>
            ))}
          </ul>
        </section>
      )}
    </div>
  );
}

/** The fields a request closed together with another takes from it. */
function closedLike(data: Request): Partial<Request> {
  return {
    status: data.status,
    closed_at: data.closed_at,
    closed_by: data.closed_by,
    photo: data.photo,
  };
}

function RequestBody({
  request,
  lang,
  date,
}: {
  request: Request;
  lang: Language;
  date: Intl.DateTimeFormat;
}) {
  const tr = (k: MessageKey, values?: Record<string, string>) => t(lang, k, values);
  const photo = request.photo;
  const album = request.album;
  const link = photo && album ? `/a/${album.slug}/${photo.id}` : undefined;
  return (
    <div className="ls-removal-body">
      {photo ? (
        <a href={link} className="ls-removal-photo" aria-label={tr('removals.open')}>
          <Thumb image={photo.image} sizes="8rem" />
        </a>
      ) : (
        <span className="ls-removal-photo ls-removal-gone">{tr('removals.photoGone')}</span>
      )}
      <div className="ls-removal-text">
        <p className="ls-meta">
          {date.format(new Date(request.created_at))}
          {album && (
            <>
              {' · '}
              <a href={`/settings/albums/${album.id}`}>{album.title}</a>
            </>
          )}
          {photo && ` · ${photo.title || photo.id}`}
          {photo?.hidden && ` · ${tr('removals.hidden')}`}
          {photo?.in_trash && ` · ${tr('removals.inTrash')}`}
        </p>
        <p className="ls-removal-reason">{request.reason}</p>
        <p>
          <strong>{request.name}</strong> · {request.contact}
        </p>
      </div>
    </div>
  );
}
