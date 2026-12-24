// Solving the bot check (`crates/server/src/check.rs`): fetch a challenge,
// find the number in a worker, send the solution; the server then sets the
// check's cookie. Used by the check page and, in the background, when a
// larger image on a page needs the check (see `recover.ts`).
import { browserApi, csrfHeader } from '../api/browser';
import { outsideReferrer } from './count';
import type { Challenge, Solution } from './pow';

function solveInWorker(challenge: Challenge): Promise<Solution | undefined> {
  return new Promise((resolve) => {
    const worker = new Worker(new URL('./pow.worker.ts', import.meta.url), {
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
export async function solveCheck(): Promise<boolean> {
  try {
    const api = browserApi();
    const { data: challenge } = await api.GET('/api/v1/check');
    if (!challenge) return false;
    const solution = await solveInWorker(challenge);
    if (!solution) return false;
    const { response } = await api.POST('/api/v1/check', {
      params: { header: await csrfHeader() },
      // Where the visitor came from: the page behind the check only sees
      // a reload.
      body: { ...solution, referrer: outsideReferrer(document.referrer, [location.host]) },
    });
    return response.ok;
  } catch {
    return false;
  }
}

let running: Promise<boolean> | undefined;

/** [`solveCheck`], once at a time: callers during an attempt share it. */
export function solveCheckOnce(): Promise<boolean> {
  running ??= solveCheck().finally(() => {
    running = undefined;
  });
  return running;
}
