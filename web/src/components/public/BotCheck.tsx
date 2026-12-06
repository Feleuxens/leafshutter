// The bot check: asks the server for a challenge, solves it in a worker,
// sends the solution, and reloads the page the visitor asked for. A few
// seconds, once every few hours.
import { useEffect, useState } from 'react';

import { browserApi, csrfHeader } from '../../api/browser';
import { t, type Language } from '../../i18n/public';
import type { Challenge, Solution } from '../../lib/pow';

interface Props {
  lang: Language;
}

type State = 'working' | 'done' | 'failed';

function solveInWorker(challenge: Challenge): Promise<Solution | undefined> {
  return new Promise((resolve) => {
    const worker = new Worker(new URL('../../lib/pow.worker.ts', import.meta.url), {
      type: 'module',
    });
    worker.onmessage = (event: MessageEvent<Solution | undefined>) => {
      worker.terminate();
      resolve(event.data);
    };
    worker.onerror = () => {
      worker.terminate();
      resolve(undefined);
    };
    worker.postMessage(challenge);
  });
}

/** One attempt: challenge, solution, cookie. Whether it worked. */
async function attempt(): Promise<boolean> {
  try {
    const api = browserApi();
    const { data: challenge } = await api.GET('/api/v1/check');
    if (!challenge) return false;
    const solution = await solveInWorker(challenge);
    if (!solution) return false;
    const { response } = await api.POST('/api/v1/check', {
      params: { header: await csrfHeader() },
      body: solution,
    });
    return response.ok;
  } catch {
    return false;
  }
}

export function BotCheck({ lang }: Props) {
  const [state, setState] = useState<State>('working');

  const finish = (ok: boolean) => {
    setState(ok ? 'done' : 'failed');
    // The page the visitor asked for, now without the check.
    if (ok) window.location.reload();
  };

  useEffect(() => {
    let cancelled = false;
    void attempt().then((ok) => {
      if (!cancelled) finish(ok);
    });
    return () => {
      cancelled = true;
    };
  }, []);

  return (
    <div className="ls-check-box" aria-live="polite">
      {state === 'working' && (
        <p className="ls-check-status">
          <span className="ls-check-spinner" aria-hidden="true" />
          {t(lang, 'check.working')}
        </p>
      )}
      {state === 'done' && <p className="ls-check-status">{t(lang, 'check.done')}</p>}
      {state === 'failed' && (
        <>
          <p className="ls-check-status">{t(lang, 'check.failed')}</p>
          <button
            type="button"
            className="ls-button ls-button--primary"
            onClick={() => {
              setState('working');
              void attempt().then(finish);
            }}
          >
            {t(lang, 'check.retry')}
          </button>
        </>
      )}
    </div>
  );
}
