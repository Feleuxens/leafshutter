// Correcting capture times (#34) in the photo editor panel: shift the
// selected photos, or every photo of one camera in the album, by hours,
// minutes and seconds; or undo the shift. Only the stored time changes,
// never the file.
import { useEffect, useState } from 'react';

import { formatShift, shiftSeconds } from '../../admin/shift';
import { browserApi, csrfHeader } from '../../api/browser';
import type { components } from '../../api/schema';
import { t, type Language, type MessageKey } from '../../i18n';

type Result = components['schemas']['TrashBatchResult'];
type Camera = components['schemas']['CameraGroup'];

interface Props {
  lang: Language;
  /** The album's short ID, for its cameras; left out for photos without an
   * album. */
  album?: string;
  /** The selected photos: short ID and their current shift. */
  selected: { id: string; shift: number }[];
  disabled: boolean;
  /** A batch is about to run, or ran: the parent shows the outcome and
   * loads the photos again, in their new order. */
  onStart: () => void;
  onDone: (result: Result | undefined, done: MessageKey) => void;
}

/** The choice that applies the shift to the selection, not to a camera. */
const SELECTION = '';

export function CaptureShift({ lang, album, selected, disabled, onStart, onDone }: Props) {
  const tr = (k: MessageKey, values?: Record<string, string>) => t(lang, k, values);
  const [later, setLater] = useState(true);
  const [hours, setHours] = useState('');
  const [minutes, setMinutes] = useState('');
  const [seconds, setSeconds] = useState('');
  const [cameras, setCameras] = useState<Camera[]>([]);
  const [scope, setScope] = useState(SELECTION);

  useEffect(() => {
    if (album === undefined) return;
    let stopped = false;
    void browserApi()
      .GET('/api/v1/albums/{id}/cameras', { params: { path: { id: album } } })
      .then(({ data }) => {
        if (!stopped && data) setCameras(data);
      })
      .catch(() => undefined);
    return () => {
      stopped = true;
    };
  }, [album]);

  const by = shiftSeconds(later, hours, minutes, seconds);
  const camera = cameras.find((c) => c.name === scope);
  const targets = camera ? camera.items : selected.map((s) => s.id);
  const shifted = selected.filter((s) => s.shift !== 0);

  async function send(
    changes: components['schemas']['MediaChanges'],
    ids: string[],
    done: MessageKey,
  ) {
    onStart();
    const { data } = await browserApi()
      .POST('/api/v1/media/batch', {
        params: { header: await csrfHeader() },
        body: { items: ids, changes },
      })
      .catch(() => ({ data: undefined }));
    onDone(data, done);
  }

  async function shift() {
    if (by === undefined) return;
    await send({ shift_capture_seconds: by }, targets, 'shift.done');
    setHours('');
    setMinutes('');
    setSeconds('');
  }

  return (
    <fieldset className="ls-edit-shift">
      <legend className="ls-field-label">{tr('shift.title')}</legend>
      <p className="ls-field-hint">{tr('shift.hint')}</p>
      <div className="ls-shift-fields">
        <select
          aria-label={tr('shift.direction')}
          value={later ? 'later' : 'earlier'}
          onChange={(e) => setLater(e.target.value === 'later')}
        >
          <option value="later">{tr('shift.later')}</option>
          <option value="earlier">{tr('shift.earlier')}</option>
        </select>
        {(
          [
            ['shift.hours', hours, setHours],
            ['shift.minutes', minutes, setMinutes],
            ['shift.seconds', seconds, setSeconds],
          ] as const
        ).map(([label, value, set]) => (
          <label key={label} className="ls-field ls-shift-part">
            <span className="ls-field-label">{tr(label)}</span>
            <input
              type="number"
              inputMode="numeric"
              min={0}
              step={1}
              value={value}
              onChange={(e) => set(e.target.value)}
            />
          </label>
        ))}
      </div>
      {cameras.length > 0 && (
        <label className="ls-field">
          <span className="ls-field-label">{tr('shift.apply')}</span>
          <select value={scope} onChange={(e) => setScope(e.target.value)}>
            <option value={SELECTION}>
              {tr('shift.selection', { count: String(selected.length) })}
            </option>
            {cameras.map((c) => (
              <option key={c.name} value={c.name}>
                {tr('shift.camera', { name: c.name, count: String(c.items.length) })}
              </option>
            ))}
          </select>
          <span className="ls-field-hint">{tr('shift.cameraHint')}</span>
        </label>
      )}
      <button
        type="button"
        className="ls-button ls-button--secondary"
        disabled={disabled || by === undefined}
        onClick={() => void shift()}
      >
        {by === undefined
          ? tr('shift.button')
          : tr('shift.buttonBy', { shift: formatShift(by), count: String(targets.length) })}
      </button>
      {shifted.length > 0 && (
        <p className="ls-field-hint">
          {shifted.length === 1
            ? tr('shift.shiftedOne', { shift: formatShift(shifted[0].shift) })
            : tr('shift.shiftedMany', { count: String(shifted.length) })}{' '}
          <button
            type="button"
            className="ls-link-button"
            disabled={disabled}
            onClick={() =>
              void send(
                { undo_capture_shift: true },
                shifted.map((s) => s.id),
                'shift.undone',
              )
            }
          >
            {tr('shift.undo')}
          </button>
        </p>
      )}
    </fieldset>
  );
}
