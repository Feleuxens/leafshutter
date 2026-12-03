// Rendered on the server only (no client directive), so it ships no JavaScript.
export function ApiStatus({ status }: { status: string }) {
  return (
    <p>
      API: <output>{status}</output>
    </p>
  );
}
