// The bot check: asks the server for a challenge, solves it in a worker,
// sends the solution, and reloads the page the visitor asked for. A few
// seconds, once every few hours.
import { useEffect, useState } from 'react';

import { t, type Language } from '../../i18n/public';
import { solveCheck as attempt } from '../../lib/solve';

interface Props {
  lang: Language;
}

type State = 'working' | 'done' | 'failed';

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
