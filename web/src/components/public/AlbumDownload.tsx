// "Download all": the album's photos (and videos, unless the album leaves
// them out) in one ZIP file, at the size the album allows (#57). The server
// builds it in the background; the button shows how far it is, then the
// browser downloads it. A built archive is reused until the album changes.
import { useState } from 'react';

import { browserApi, csrfHeader } from '../../api/browser';
import type { components } from '../../api/schema';
import { t, type Language } from '../../i18n/public';
import { LineIcon } from '../ui/LineIcon';

type Status = components['schemas']['ArchiveStatus'];

interface Props {
  lang: Language;
  album: string;
  secret?: string;
}

const POLL_MS = 2000;
/** About ten minutes; large albums with videos may take longer. */
const ATTEMPTS = 300;

export function AlbumDownload({ lang, album, secret }: Props) {
  const [progress, setProgress] = useState<number>();
  const [message, setMessage] = useState<string>();
  const params = { path: { id: album }, query: { secret } };

  function finish(status: Status): boolean {
    if (status.state === 'ready' && status.download) {
      setProgress(undefined);
      window.location.assign(status.download);
      return true;
    }
    if (status.state === 'failed') {
      setProgress(undefined);
      setMessage(t(lang, 'archive.failed'));
      return true;
    }
    setProgress(status.progress);
    return false;
  }

  async function start() {
    setMessage(undefined);
    setProgress(0);
    const { data, error } = await browserApi()
      .POST('/api/v1/albums/{id}/archive', {
        params: { ...params, header: await csrfHeader() },
      })
      .catch(() => ({ data: undefined, error: undefined }));
    if (!data) {
      setProgress(undefined);
      setMessage(
        error?.error === 'archive_too_large'
          ? t(lang, 'archive.tooLarge', { limit: error.params?.limit ?? '' })
          : error?.error === 'archive_empty'
            ? t(lang, 'archive.empty')
            : t(lang, 'archive.failed'),
      );
      return;
    }
    if (finish(data)) return;
    for (let i = 0; i < ATTEMPTS; i += 1) {
      await new Promise((resolve) => window.setTimeout(resolve, POLL_MS));
      const { data: status } = await browserApi()
        .GET('/api/v1/albums/{id}/archive', { params })
        .catch(() => ({ data: undefined }));
      if (!status) break;
      if (finish(status)) return;
    }
    setProgress(undefined);
    setMessage(t(lang, 'archive.failed'));
  }

  const busy = progress !== undefined;
  return (
    <div className="ls-download">
      <button
        type="button"
        className="ls-button ls-button--secondary"
        disabled={busy}
        aria-live="polite"
        onClick={() => void start()}
      >
        <LineIcon name="download" />
        <span>
          {busy
            ? t(lang, 'archive.preparing', { percent: String(Math.round(progress * 100)) })
            : t(lang, 'archive.label')}
        </span>
      </button>
      {message && (
        <p className="ls-download-error" role="alert">
          {message}
        </p>
      )}
    </div>
  );
}
