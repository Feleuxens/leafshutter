// Placeholder until the generated API client arrives (#3).

export type Health = { status: string };

/** Asks the API server whether it is alive. Never throws: a failure is reported as a status. */
export async function fetchHealth(
  apiUrl: string,
  fetchImpl: typeof fetch = fetch,
): Promise<Health> {
  try {
    const response = await fetchImpl(new URL('/api/health', apiUrl), {
      signal: AbortSignal.timeout(2000),
    });
    if (!response.ok) {
      return { status: `error ${response.status}` };
    }
    return (await response.json()) as Health;
  } catch {
    return { status: 'unreachable' };
  }
}
