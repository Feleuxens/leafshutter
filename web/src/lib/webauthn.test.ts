import { describe, expect, it } from 'vitest';

import { creationOptions, fromBase64url, requestOptions, toBase64url } from './webauthn';

describe('base64url', () => {
  it('round-trips bytes without padding', () => {
    const bytes = new Uint8Array([0, 1, 2, 250, 251, 252, 253, 254, 255]);
    const text = toBase64url(bytes);
    expect(text).not.toMatch(/[+/=]/);
    expect(new Uint8Array(fromBase64url(text))).toEqual(bytes);
    expect(toBase64url(fromBase64url('AQID'))).toBe('AQID');
  });
});

describe('WebAuthn options', () => {
  it('turns the binary fields of creation options into bytes', () => {
    const options = creationOptions({
      publicKey: {
        challenge: 'AQID',
        rp: { id: 'photos.example.test', name: 'Photos' },
        user: { id: 'BAUG', name: 'anna', displayName: 'Anna' },
        excludeCredentials: [{ type: 'public-key', id: 'BwgJ' }],
      },
    });
    expect(new Uint8Array(options.challenge as ArrayBuffer)).toEqual(new Uint8Array([1, 2, 3]));
    expect(new Uint8Array(options.user.id as ArrayBuffer)).toEqual(new Uint8Array([4, 5, 6]));
    expect(new Uint8Array(options.excludeCredentials![0].id as ArrayBuffer)).toEqual(
      new Uint8Array([7, 8, 9]),
    );
    expect(options.rp.name).toBe('Photos');
  });

  it('turns the binary fields of request options into bytes', () => {
    const options = requestOptions({
      publicKey: { challenge: 'AQID', allowCredentials: [{ type: 'public-key', id: 'BwgJ' }] },
    });
    expect(new Uint8Array(options.allowCredentials![0].id as ArrayBuffer)).toEqual(
      new Uint8Array([7, 8, 9]),
    );
  });
});
