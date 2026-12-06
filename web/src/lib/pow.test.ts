import { createHash } from 'node:crypto';

import { describe, expect, it } from 'vitest';

import { solve } from './pow';

const sha = (text: string) => createHash('sha256').update(text).digest('hex');

describe('proof of work', () => {
  it('finds the number the server chose', async () => {
    const salt = 'abc?expires=1';
    const solution = await solve(
      {
        algorithm: 'SHA-256',
        challenge: sha(`${salt}1234`),
        maxnumber: 5000,
        salt,
        signature: 's',
      },
      100,
    );
    expect(solution?.number).toBe(1234);
    expect(solution?.signature).toBe('s');
  });

  it('gives up outside the range', async () => {
    const salt = 'x';
    expect(
      await solve({
        algorithm: 'SHA-256',
        challenge: sha(`${salt}99`),
        maxnumber: 50,
        salt,
        signature: '',
      }),
    ).toBeUndefined();
  });
});
