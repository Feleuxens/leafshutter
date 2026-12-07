import { describe, expect, it } from 'vitest';

import { replacementMetadata } from './replace';

describe('replacementMetadata', () => {
  it('names the item instead of an album', () => {
    const file = { name: 'finish.jpg', type: 'image/jpeg', lastModified: 1747476000000 };
    expect(replacementMetadata(file, 'aB3dE5gH7j', [])).toEqual({
      replace: 'aB3dE5gH7j',
      filename: 'finish.jpg',
      filetype: 'image/jpeg',
      lastModified: '1747476000000',
    });
  });

  it('carries the metadata to remove', () => {
    const file = { name: 'a.jpg', type: '', lastModified: 0 };
    const meta = replacementMetadata(file, 'aB3dE5gH7j', ['gps_position']);
    expect(meta.removeMetadata).toBe('gps_position');
    expect(meta.album).toBeUndefined();
  });
});
