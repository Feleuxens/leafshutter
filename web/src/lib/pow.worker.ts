// Runs the proof of work off the main thread, so the page stays responsive.
import { solve, type Challenge } from './pow';

self.onmessage = async (event: MessageEvent<Challenge>) => {
  self.postMessage(await solve(event.data));
};
