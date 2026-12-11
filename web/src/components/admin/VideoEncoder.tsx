// The video encoder (#50), in Settings → Server: software by default, or a
// hardware encoder the worker's container has a device for. "Test encoder"
// has a worker encode a short generated clip with the chosen encoder, as
// H.264 and as HEVC Main 10, and shows what came of it. A value
// LEAFSHUTTER_VIDEO_ENCODER fixes is shown read-only, and can still be tested.
import { useEffect, useRef, useState, type SubmitEvent } from 'react';

import { browserApi, csrfHeader, saveSetting } from '../../api/browser';
import type { components } from '../../api/schema';
import { t, type Language, type MessageKey } from '../../i18n';
import { StatusLine, type Status } from './StatusLine';

type Encoder = components['schemas']['Encoder'];
type EncoderValue = components['schemas']['EncoderValue'];

const ENCODERS: Encoder[] = ['software', 'vaapi', 'qsv', 'nvenc'];
/** How long the page waits for a worker to run the test, in seconds. */
const TEST_TIMEOUT_POLLS = 120;

interface Props {
  lang: Language;
  initial: EncoderValue;
  /** A worker reported recently: someone runs the test. */
  workerRunning: boolean;
}

export function VideoEncoder({ lang, initial, workerRunning }: Props) {
  const tr = (key: MessageKey, values?: Record<string, string>) => t(lang, key, values);
  const [value, setValue] = useState<Encoder>(initial.value);
  const [saved, setSaved] = useState<Encoder>(initial.value);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<Status>();
  const [test, setTest] = useState<Status & { running?: boolean }>();
  const polling = useRef<number | undefined>(undefined);
  useEffect(() => () => window.clearInterval(polling.current), []);

  async function save(event: SubmitEvent) {
    event.preventDefault();
    setBusy(true);
    setStatus(undefined);
    const error = await saveSetting('worker.video_encoder', value);
    setBusy(false);
    if (error !== undefined) {
      setStatus({ kind: 'error', text: error || tr('settings.failed') });
      return;
    }
    setSaved(value);
    setStatus({ kind: 'ok', text: tr('server.saved') });
  }

  async function runTest() {
    window.clearInterval(polling.current);
    const encoder = initial.env ? initial.value : value;
    setTest({ kind: 'ok', text: tr('encoder.testing'), running: true });
    const { data } = await browserApi()
      .POST('/api/v1/admin/encoder-tests', {
        params: { header: await csrfHeader() },
        body: { encoder },
      })
      .catch(() => ({ data: undefined }));
    if (!data) {
      setTest({ kind: 'error', text: tr('settings.failed') });
      return;
    }
    let polls = 0;
    polling.current = window.setInterval(async () => {
      polls += 1;
      const { data: result } = await browserApi()
        .GET('/api/v1/admin/encoder-tests/{id}', { params: { path: { id: data.id } } })
        .catch(() => ({ data: undefined }));
      if (result?.status === 'passed') {
        window.clearInterval(polling.current);
        setTest({ kind: 'ok', text: tr('encoder.passed', { encoder: label(encoder) }) });
      } else if (result?.status === 'failed') {
        window.clearInterval(polling.current);
        setTest({
          kind: 'error',
          text: tr('encoder.failed', { encoder: label(encoder), error: result.message ?? '' }),
        });
      } else if (polls > TEST_TIMEOUT_POLLS) {
        window.clearInterval(polling.current);
        setTest({ kind: 'error', text: tr('encoder.noAnswer') });
      }
    }, 1000);
  }

  const label = (encoder: Encoder) => tr(`encoder.${encoder}` as MessageKey);

  return (
    <form className="ls-card ls-settings-card ls-form" onSubmit={(e) => void save(e)}>
      <h2>{tr('encoder.title')}</h2>
      {initial.env ? (
        <div className="ls-field">
          <span className="ls-field-label">{tr('encoder.label')}</span>
          <span className="ls-field-value">{label(initial.value)}</span>
          <span className="ls-field-hint">{tr('server.fixedBy', { variable: initial.env })}</span>
        </div>
      ) : (
        <label className="ls-field">
          <span className="ls-field-label">{tr('encoder.label')}</span>
          <select value={value} onChange={(e) => setValue(e.target.value as Encoder)}>
            {ENCODERS.map((e) => (
              <option key={e} value={e}>
                {label(e)}
              </option>
            ))}
          </select>
        </label>
      )}
      <p className="ls-field-hint">{tr('encoder.hint')}</p>
      {!workerRunning && <p className="ls-field-hint">{tr('encoder.noWorker')}</p>}
      <StatusLine status={test} />
      <StatusLine status={status} />
      <div className="ls-settings-actions">
        <button
          type="button"
          className="ls-button ls-button--secondary"
          disabled={test?.running === true}
          onClick={() => void runTest()}
        >
          {tr('encoder.test')}
        </button>
        {!initial.env && (
          <button
            type="submit"
            className="ls-button ls-button--primary"
            disabled={busy || value === saved}
          >
            {tr('settings.save')}
          </button>
        )}
      </div>
    </form>
  );
}
