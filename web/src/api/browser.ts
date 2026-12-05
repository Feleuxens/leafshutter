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

/**
 * Sends a file as the raw request body (uploads the typed client doesn't
 * model). Resolves with the parsed answer; `message` is the API's error text.
 */
export async function sendFile(
  method: 'PUT' | 'POST',
  path: string,
  file: Blob,
  contentType = 'application/octet-stream',
): Promise<{ ok: boolean; body?: unknown; message?: string }> {
  const response = await fetch(path, {
    method,
    headers: { ...(await csrfHeader()), 'Content-Type': contentType },
    body: file,
  }).catch(() => undefined);
  const body: unknown = await response?.json().catch(() => undefined);
  const message = (body as { message?: string } | undefined)?.message;
  return { ok: !!response?.ok, body, message };
}

/** Saves one admin setting. Resolves with nothing when saved, otherwise
 * with the API's error text ('' when there is none). */
export async function saveSetting(key: string, value: unknown): Promise<string | undefined> {
  const { response, error } = await browserApi()
    .PUT('/api/v1/admin/settings/{key}', {
      params: { path: { key }, header: await csrfHeader() },
      body: { value: value as never },
    })
    .catch(() => ({ response: undefined, error: undefined }));
  return response?.ok ? undefined : (error?.message ?? '');
}
