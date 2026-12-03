import type { ApiClient } from './client';
import type { components } from './schema';

export type HealthStatus = components['schemas']['HealthStatus'] | 'unreachable';

/** Asks the API server whether it is alive. Never throws: a failure is reported as a status. */
export async function apiHealth(api: ApiClient): Promise<HealthStatus> {
  try {
    const { data } = await api.GET('/api/health', { signal: AbortSignal.timeout(2000) });
    return data?.status ?? 'unreachable';
  } catch {
    return 'unreachable';
  }
}
