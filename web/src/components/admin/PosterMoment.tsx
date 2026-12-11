// The poster frame of one video: the moment, in seconds, that the album grid
// shows. Empty means the default, one second in. The worker makes the poster
// again; the old one stays until the new one is ready.
import { useState, type SubmitEvent } from 'react';

import { browserApi, csrfHeader } from '../../api/browser';
import type { components } from '../../api/schema';
import { t, type Language, type MessageKey } from '../../i18n';
import { formatDuration } from '../../lib/format';

type Item = components['schemas']['AlbumItem'];

interface Props {
  lang: Language;
  video: Item;
  onChosen: (posterTimeMs: number | null) => void;
  onFailed: (message: string) => void;
}

export function PosterMoment({ lang, video, onChosen, onFailed }: Props) {
  const tr = (k: MessageKey, values?: Record<string, string>) => t(lang, k, values);
  const duration = (video.duration_ms ?? 0) / 1000;
  const start = video.poster_time_ms == null ? '' : String(video.poster_time_ms / 1000);
  const [value, setValue] = useState(start);
  const [busy, setBusy] = useState(false);

  async function save(event: SubmitEvent) {
    event.preventDefault();
    const seconds = value.trim() === '' ? null : Number(value);
    if (seconds !== null && (!Number.isFinite(seconds) || seconds < 0 || seconds >= duration)) {
      onFailed(tr('photos.posterOutside', { duration: formatDuration(duration) }));
      return;
    }
    const timeMs = seconds === null ? null : Math.round(seconds * 1000);
    setBusy(true);
    const { response, error } = await browserApi()
      .PUT('/api/v1/media/{id}/poster', {
        params: { path: { id: video.id }, header: await csrfHeader() },
        body: { time_ms: timeMs },
      })
      .catch(() => ({ response: undefined, error: undefined }));
    setBusy(false);
    if (!response?.ok) {
      onFailed(error?.message || tr('settings.failed'));
      return;
    }
    onChosen(timeMs);
  }

  return (
    <form className="ls-field" onSubmit={(e) => void save(e)}>
      <label className="ls-field-label" htmlFor="ls-poster-moment">
        {tr('photos.poster')}
      </label>
      <input
        id="ls-poster-moment"
        type="number"
        inputMode="decimal"
        min={0}
        max={Math.max(0, duration - 0.1)}
        step={0.1}
        value={value}
        placeholder="1"
        onChange={(e) => setValue(e.target.value)}
      />
      <span className="ls-field-hint">
        {tr('photos.posterHint', { duration: formatDuration(duration) })}
      </span>
      <button type="submit" className="ls-button" disabled={busy || value === start}>
        {tr('photos.posterSave')}
      </button>
    </form>
  );
}
