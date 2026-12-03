import { describe, expect, it } from 'vitest';

import { createApiClient } from './client';
import { apiHealth } from './health';

const client = (fakeFetch: () => Promise<Response>) =>
  createApiClient('http://api.test', fakeFetch as typeof fetch);

describe('apiHealth', () => {
  it('returns the status the server reports', async () => {
    expect(await apiHealth(client(async () => Response.json({ status: 'ok' })))).toBe('ok');
  });

  it('reports an error response as unreachable', async () => {
    const unavailable = async () => new Response(null, { status: 503 });
    expect(await apiHealth(client(unavailable))).toBe('unreachable');
  });

  it('reports a network failure as unreachable instead of throwing', async () => {
    const failing = async () => {
      throw new TypeError('fetch failed');
    };
    expect(await apiHealth(client(failing))).toBe('unreachable');
  });
});
