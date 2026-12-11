// "New album": a title and, optionally, the album to put it in. Everything
// else has defaults; new albums are private.
import { useState, type SubmitEvent } from 'react';

import { browserApi, csrfHeader } from '../../api/browser';

interface Props {
  parents: { id: string; label: string }[];
  parent?: string;
  labels: {
    title: string;
    parent: string;
    noParent: string;
    hint: string;
    create: string;
    working: string;
    failed: string;
    titleRequired: string;
    cancel: string;
  };
}

export function NewAlbumForm({ parents, parent, labels }: Props) {
  const [error, setError] = useState<string>();
  const [invalid, setInvalid] = useState(false);
  const [busy, setBusy] = useState(false);

  async function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    const form = new FormData(event.currentTarget);
    const title = String(form.get('title') ?? '').trim();
    if (!title) {
      setInvalid(true);
      setError(labels.titleRequired);
      return;
    }
    setInvalid(false);
    setBusy(true);
    setError(undefined);
    try {
      const chosen = String(form.get('parent') ?? '');
      const { data } = await browserApi().POST('/api/v1/albums', {
        params: { header: await csrfHeader() },
        body: { title, parent: chosen || null },
      });
      if (data) {
        window.location.assign(`/settings/albums/${data.id}`);
        return;
      }
      setError(labels.failed);
    } catch {
      setError(labels.failed);
    }
    setBusy(false);
  }

  return (
    <form className="ls-form ls-card ls-narrow" onSubmit={submit} noValidate>
      <label className="ls-field">
        <span className="ls-field-label">{labels.title}</span>
        <input
          name="title"
          required
          autoFocus
          maxLength={200}
          aria-invalid={invalid || undefined}
        />
      </label>
      <label className="ls-field">
        <span className="ls-field-label">{labels.parent}</span>
        <select name="parent" defaultValue={parent ?? ''}>
          <option value="">{labels.noParent}</option>
          {parents.map((p) => (
            <option key={p.id} value={p.id}>
              {p.label}
            </option>
          ))}
        </select>
      </label>
      <p className="ls-field-hint">{labels.hint}</p>
      <p className="ls-form-error" role="alert">
        {error}
      </p>
      <div className="ls-admin-actions">
        <button className="ls-button ls-button--primary" type="submit" disabled={busy}>
          {busy ? labels.working : labels.create}
        </button>
        <a className="ls-button ls-button--secondary" href="/settings/albums">
          {labels.cancel}
        </a>
      </div>
    </form>
  );
}
