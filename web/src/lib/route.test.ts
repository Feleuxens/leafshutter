import { describe, expect, it } from 'vitest';

import { parseAlbumParam } from './route';

describe('album URLs', () => {
  it('splits slug and secret', () => {
    expect(parseAlbumParam('city-run-2026')).toEqual({ slug: 'city-run-2026', secret: undefined });
    expect(parseAlbumParam('city-run~AbCdEfGhIjKlMnOpQrStUv')).toEqual({
      slug: 'city-run',
      secret: 'AbCdEfGhIjKlMnOpQrStUv',
    });
  });
  it('rejects anything else', () => {
    for (const bad of [
      undefined,
      '',
      'Upper',
      'a/b',
      'x~short',
      '../etc',
      'x~AbCdEfGhIjKlMnOpQrSt!v',
    ]) {
      expect(parseAlbumParam(bad), String(bad)).toBeUndefined();
    }
  });
});
