import { describe, expect, it } from 'vitest';

import { checkRequired, passwordRequired } from './check';

describe('checkRequired', () => {
  it('finds the check among errors and keeps its preview', () => {
    const preview = { title: 'Race', description: '', image: null };
    expect(checkRequired(undefined, { error: 'check_required', preview })).toEqual({ preview });
    expect(checkRequired({ error: 'check_required' })).toEqual({ preview: null });
    expect(checkRequired({ error: 'not_found' }, undefined)).toBeUndefined();
  });
});

describe('passwordRequired', () => {
  it('finds the password request and the album title', () => {
    const preview = { title: 'Client', description: '', image: null };
    expect(passwordRequired({ error: 'password_required', preview })).toEqual({ title: 'Client' });
    expect(passwordRequired(undefined, { error: 'password_required' })).toEqual({ title: null });
    expect(passwordRequired({ error: 'check_required', preview })).toBeUndefined();
  });
});
