// The only way the web app talks to the server. Types come from the generated
// schema (`just gen`), so an API change that breaks a caller fails the build.
import createClient, { type Client } from 'openapi-fetch';

import type { paths } from './schema';

export type ApiClient = Client<paths>;

/**
 * Creates an API client.
 *
 * On the server, pass `LEAFSHUTTER_API_URL` as `baseUrl`. In the browser, use
 * an empty `baseUrl`, so requests go to the same origin.
 */
export function createApiClient(
  baseUrl: string,
  fetchImpl: typeof fetch = fetch,
  headers: Record<string, string> = {},
): ApiClient {
  return createClient<paths>({ baseUrl, fetch: fetchImpl, headers });
}

/**
 * An API client for server-side rendering on behalf of a visitor.
 *
 * Passes the visitor's cookie through, so the API sees their session, and
 * their browser for the list of sessions. Adds the visitor's address to
 * `X-Forwarded-For`; the API believes it only when the web app's address is
 * listed in `LEAFSHUTTER_TRUSTED_PROXIES`.
 */
export function apiForVisitor(
  request: Request,
  clientAddress: string | undefined,
  baseUrl: string,
  fetchImpl: typeof fetch = fetch,
  requestId?: string,
): ApiClient {
  const headers: Record<string, string> = {};
  // The same ID in the web app's and the API's logs.
  if (requestId) headers['x-request-id'] = requestId;
  for (const name of ['cookie', 'user-agent']) {
    const value = request.headers.get(name);
    if (value) headers[name] = value;
  }
  if (clientAddress) {
    const forwarded = request.headers.get('x-forwarded-for');
    headers['x-forwarded-for'] = forwarded ? `${forwarded}, ${clientAddress}` : clientAddress;
  }
  return createApiClient(baseUrl, fetchImpl, headers);
}
