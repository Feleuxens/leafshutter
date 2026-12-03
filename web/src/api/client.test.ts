import { describe, expect, it } from 'vitest';

import { apiForVisitor } from './client';

/** A fetch that records the request and answers like the session route. */
function recordingFetch() {
  const seen: Request[] = [];
  const fetchImpl = async (input: Request) => {
    seen.push(input);
    return Response.json({ user: null, csrf_token: 'token' });
  };
  return { seen, fetchImpl: fetchImpl as unknown as typeof fetch };
}

describe('apiForVisitor', () => {
  it("passes the visitor's cookie and browser through", async () => {
    const visitor = new Request('http://localhost:4321/a/album', {
      headers: { cookie: '__Host-ls_session=abc', 'user-agent': 'Safari' },
    });
    const { seen, fetchImpl } = recordingFetch();
    await apiForVisitor(visitor, '198.51.100.7', 'http://api.test', fetchImpl).GET(
      '/api/v1/auth/session',
    );

    expect(seen).toHaveLength(1);
    expect(seen[0].url).toBe('http://api.test/api/v1/auth/session');
    expect(seen[0].headers.get('cookie')).toBe('__Host-ls_session=abc');
    expect(seen[0].headers.get('user-agent')).toBe('Safari');
    expect(seen[0].headers.get('x-forwarded-for')).toBe('198.51.100.7');
  });

  it('appends the visitor to an existing forwarded chain', async () => {
    const visitor = new Request('http://localhost:4321/', {
      headers: { 'x-forwarded-for': '203.0.113.1' },
    });
    const { seen, fetchImpl } = recordingFetch();
    await apiForVisitor(visitor, '10.0.0.2', 'http://api.test', fetchImpl).GET(
      '/api/v1/auth/session',
    );
    expect(seen[0].headers.get('x-forwarded-for')).toBe('203.0.113.1, 10.0.0.2');
  });

  it('sends no cookie when the visitor has none', async () => {
    const { seen, fetchImpl } = recordingFetch();
    await apiForVisitor(
      new Request('http://localhost/'),
      undefined,
      'http://api.test',
      fetchImpl,
    ).GET('/api/v1/auth/session');
    expect(seen[0].headers.get('cookie')).toBeNull();
    expect(seen[0].headers.get('x-forwarded-for')).toBeNull();
  });
});
