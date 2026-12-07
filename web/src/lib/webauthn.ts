// Passkeys in the browser (#19): the server sends WebAuthn options as JSON
// (binary fields in base64url, as webauthn-rs writes them) and expects the
// credential back in the same form. Converted by hand, so browsers without
// `PublicKeyCredential.parseCreationOptionsFromJSON` work too.

/** Base64url (no padding) to bytes. */
export function fromBase64url(text: string): ArrayBuffer {
  const base64 = text.replace(/-/g, '+').replace(/_/g, '/');
  const padded = base64 + '='.repeat((4 - (base64.length % 4)) % 4);
  const binary = atob(padded);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) bytes[i] = binary.charCodeAt(i);
  return bytes.buffer;
}

/** Bytes to base64url without padding. */
export function toBase64url(buffer: ArrayBuffer | ArrayBufferView): string {
  const bytes =
    buffer instanceof ArrayBuffer
      ? new Uint8Array(buffer)
      : new Uint8Array(buffer.buffer, buffer.byteOffset, buffer.byteLength);
  let binary = '';
  for (const byte of bytes) binary += String.fromCharCode(byte);
  return btoa(binary).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
}

/** Whether this browser can use passkeys at all. */
export function passkeysSupported(): boolean {
  return typeof window !== 'undefined' && 'PublicKeyCredential' in window;
}

type Json = Record<string, unknown>;

function withIds(list: unknown): Json[] | undefined {
  if (!Array.isArray(list)) return undefined;
  return list.map((c: Json) => ({ ...c, id: fromBase64url(String(c.id)) }));
}

/** The `publicKey` options for `navigator.credentials.create`. */
export function creationOptions(options: unknown): PublicKeyCredentialCreationOptions {
  const publicKey = (options as { publicKey: Json }).publicKey;
  const user = publicKey.user as Json;
  return {
    ...publicKey,
    challenge: fromBase64url(String(publicKey.challenge)),
    user: { ...user, id: fromBase64url(String(user.id)) },
    excludeCredentials: withIds(publicKey.excludeCredentials),
  } as unknown as PublicKeyCredentialCreationOptions;
}

/** The `publicKey` options for `navigator.credentials.get`. */
export function requestOptions(options: unknown): PublicKeyCredentialRequestOptions {
  const publicKey = (options as { publicKey: Json }).publicKey;
  return {
    ...publicKey,
    challenge: fromBase64url(String(publicKey.challenge)),
    allowCredentials: withIds(publicKey.allowCredentials),
  } as unknown as PublicKeyCredentialRequestOptions;
}

/** A new passkey, as JSON for the server. Rejects when the person cancels. */
export async function createPasskey(options: unknown): Promise<Json> {
  const credential = (await navigator.credentials.create({
    publicKey: creationOptions(options),
  })) as PublicKeyCredential | null;
  if (!credential) throw new Error('no passkey');
  const response = credential.response as AuthenticatorAttestationResponse;
  return {
    id: credential.id,
    rawId: toBase64url(credential.rawId),
    type: credential.type,
    response: {
      clientDataJSON: toBase64url(response.clientDataJSON),
      attestationObject: toBase64url(response.attestationObject),
      transports: response.getTransports?.() ?? [],
    },
    clientExtensionResults: credential.getClientExtensionResults(),
  };
}

/** An answer from an existing passkey, as JSON for the server. */
export async function answerWithPasskey(options: unknown): Promise<Json> {
  const credential = (await navigator.credentials.get({
    publicKey: requestOptions(options),
  })) as PublicKeyCredential | null;
  if (!credential) throw new Error('no passkey');
  const response = credential.response as AuthenticatorAssertionResponse;
  return {
    id: credential.id,
    rawId: toBase64url(credential.rawId),
    type: credential.type,
    response: {
      clientDataJSON: toBase64url(response.clientDataJSON),
      authenticatorData: toBase64url(response.authenticatorData),
      signature: toBase64url(response.signature),
      userHandle: response.userHandle ? toBase64url(response.userHandle) : null,
    },
    clientExtensionResults: credential.getClientExtensionResults(),
  };
}
