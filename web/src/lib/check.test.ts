import { describe, expect, it } from 'vitest';

import { checkRequired } from './check';

describe('checkRequired', () => {
  it('finds the check among errors and keeps its preview', () => {
    const preview = { title: 'Race', description: '', image: null };
    expect(checkRequired(undefined, { error: 'check_required', preview })).toEqual({ preview });
    expect(checkRequired({ error: 'check_required' })).toEqual({ preview: null });
    expect(checkRequired({ error: 'not_found' }, undefined)).toBeUndefined();
  });
});
