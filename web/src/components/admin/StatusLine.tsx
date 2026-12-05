// The result of the last action on a screen: saved, or what went wrong.
export type Status = { kind: 'ok' | 'error'; text: string } | undefined;

export function StatusLine({ status }: { status: Status }) {
  return (
    <p className={status?.kind === 'error' ? 'ls-form-error' : 'ls-settings-status'} role="status">
      {status?.text}
    </p>
  );
}
