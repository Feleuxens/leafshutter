import { createHash } from 'node:crypto';

import { describe, expect, it } from 'vitest';

import { sha256 } from './checksum';

describe('checksum', () => {
  it('matches the SHA-256 the server computes, across pieces', async () => {
    const bytes = new Uint8Array(100_003).map((_, i) => (i * 31) % 251);
    const expected = createHash('sha256').update(bytes).digest('hex');
    expect(await sha256(new Blob([bytes]))).toBe(expected);
    expect(await sha256(new Blob([bytes]), 4096)).toBe(expected);
    expect(await sha256(new Blob([]))).toBe(createHash('sha256').digest('hex'));
  });
});
