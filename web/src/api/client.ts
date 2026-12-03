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
export function createApiClient(baseUrl: string, fetchImpl: typeof fetch = fetch): ApiClient {
  return createClient<paths>({ baseUrl, fetch: fetchImpl });
}
