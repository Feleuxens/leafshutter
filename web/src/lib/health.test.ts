import { describe, expect, it } from 'vitest';

import { fetchHealth } from './health';

describe('fetchHealth', () => {
  it('returns the status the server reports', async () => {
    const fakeFetch = async () => Response.json({ status: 'ok' });
    expect(await fetchHealth('http://api.test', fakeFetch)).toEqual({ status: 'ok' });
  });

  it('reports an error status instead of throwing', async () => {
    const fakeFetch = async () => new Response(null, { status: 503 });
    expect(await fetchHealth('http://api.test', fakeFetch)).toEqual({ status: 'error 503' });
  });

  it('reports an unreachable server instead of throwing', async () => {
    const fakeFetch = async () => {
      throw new TypeError('fetch failed');
    };
    expect(await fetchHealth('http://api.test', fakeFetch)).toEqual({ status: 'unreachable' });
  });
});
