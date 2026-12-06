// The bot check's proof of work: find the number whose SHA-256 together
// with the salt gives the challenge. Kept free of browser-only APIs except
// `crypto.subtle`, so it runs in a worker and in tests.

export interface Challenge {
  algorithm: string;
  challenge: string;
  maxnumber: number;
  salt: string;
  signature: string;
}

export interface Solution {
  algorithm: string;
  challenge: string;
  number: number;
  salt: string;
  signature: string;
}

const encoder = new TextEncoder();

async function hex(text: string): Promise<string> {
  const digest = await crypto.subtle.digest('SHA-256', encoder.encode(text));
  return Array.from(new Uint8Array(digest), (b) => b.toString(16).padStart(2, '0')).join('');
}

/** Tries numbers in batches (digests run in parallel) until one matches.
 * `undefined` if none in the range does. */
export async function solve(challenge: Challenge, batch = 500): Promise<Solution | undefined> {
  for (let start = 0; start <= challenge.maxnumber; start += batch) {
    const end = Math.min(start + batch - 1, challenge.maxnumber);
    const numbers = Array.from({ length: end - start + 1 }, (_, i) => start + i);
    const hashes = await Promise.all(numbers.map((n) => hex(`${challenge.salt}${n}`)));
    const found = hashes.indexOf(challenge.challenge);
    if (found >= 0) {
      return {
        algorithm: challenge.algorithm,
        challenge: challenge.challenge,
        number: numbers[found],
        salt: challenge.salt,
        signature: challenge.signature,
      };
    }
  }
  return undefined;
}
