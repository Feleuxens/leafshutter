import { describe, expect, it } from 'vitest';

import { createApiClient } from '../api/client';
import { countTexts, report } from './count';

describe('report', () => {
  it('sends the event without waiting and never throws', async () => {
    const seen: Request[] = [];
    const fetchImpl = (async (input: Request) => {
      seen.push(input);
      throw new Error('offline');
    }) as unknown as typeof fetch;
    const api = createApiClient('http://api.test', fetchImpl);
    report(api, 'share', { album: 'AbCdEfGhIj', secret: 's3cret', item: 'KlMnOpQrSt' });
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(seen).toHaveLength(1);
    expect(seen[0].method).toBe('POST');
    expect(seen[0].url).toBe('http://api.test/api/v1/albums/AbCdEfGhIj/events?secret=s3cret');
    expect(await seen[0].json()).toEqual({ event: 'share', item: 'KlMnOpQrSt' });
  });
});

describe('countTexts', () => {
  it('shows only the counters the album shows, rounded', () => {
    expect(countTexts(null, 'en')).toEqual([]);
    expect(countTexts({ views: 1, downloads: null, shares: null }, 'en')).toEqual(['1 view']);
    expect(countTexts({ views: 12_345, downloads: 2, shares: null }, 'en')).toEqual([
      '12.3K views',
      '2 downloads',
    ]);
    expect(countTexts({ views: null, downloads: null, shares: 3 }, 'de')).toEqual([
      '3-mal geteilt',
    ]);
  });
});
