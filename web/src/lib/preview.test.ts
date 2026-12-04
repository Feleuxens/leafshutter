import { describe, expect, it } from 'vitest';

import { DEFAULT_SITE } from '../site';
import { applyPreview, decodePreview, encodePreview } from './preview';

describe('preview', () => {
  it('round-trips through the address', () => {
    const preview = { theme: { palette: 'paper', fonts: { heading: 'fraunces', text: 'inter' } } };
    expect(decodePreview(encodePreview(preview))).toEqual(preview);
    expect(decodePreview('not base64 json')).toBeUndefined();
    expect(decodePreview(null)).toBeUndefined();
  });

  it('applies only theme values it knows', () => {
    const info = applyPreview(DEFAULT_SITE, { theme: { palette: 'slate', name: 'x' } as never });
    expect(info.theme.palette).toBe('slate');
    expect(info.name).toBe(DEFAULT_SITE.name);
  });
});
