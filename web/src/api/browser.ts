// The API client for React islands in the browser. Same-origin requests;
// state-changing ones carry the CSRF token from GET /api/v1/auth/session,
// which the schema lists as a required header.
import { createApiClient, type ApiClient } from './client';

let client: ApiClient | undefined;
let csrfToken: string | undefined;

export function browserApi(): ApiClient {
  client ??= createApiClient('');
  return client;
}

/** The CSRF token for this session, fetched once. */
export async function csrf(refresh = false): Promise<string> {
  if (!csrfToken || refresh) {
    const { data } = await browserApi().GET('/api/v1/auth/session');
    csrfToken = data?.csrf_token ?? '';
  }
  return csrfToken;
}

/** The header parameter for state-changing requests. */
export async function csrfHeader(): Promise<{ 'X-CSRF-Token': string }> {
  return { 'X-CSRF-Token': await csrf() };
}

/** Replace or forget the token, for example after signing in or out. */
export function setCsrf(token: string | undefined): void {
  csrfToken = token;
}
