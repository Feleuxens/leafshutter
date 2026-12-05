// The video badge of Badge.astro, for React islands: a play icon and the
// length. Screen readers hear "Video, 1:05".
import { t, type Language } from '../../i18n/public';
import { formatDuration } from '../../lib/format';
import { LineIcon } from './LineIcon';

interface Props {
  lang: Language;
  /** Length in milliseconds; unknown until the video is processed. */
  durationMs: number | null | undefined;
  onPhoto?: boolean;
  className?: string;
}

export function VideoBadge({ lang, durationMs, onPhoto = false, className }: Props) {
  const time = durationMs == null ? '' : formatDuration(durationMs / 1000);
  const label = t(lang, 'badge.video', { duration: time }).replace(/, $/, '');
  const classes = ['ls-badge', 'ls-badge--video', onPhoto && 'ls-badge--on-photo', className];
  return (
    <span className={classes.filter(Boolean).join(' ')} aria-label={label} title={label}>
      <LineIcon name="play" />
      {time && <span aria-hidden="true">{time}</span>}
    </span>
  );
}
