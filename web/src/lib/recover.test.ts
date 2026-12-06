import { describe, expect, it, vi } from 'vitest';

import { isMediaUrl, recoverable, recovery } from './recover';

const ORIGIN = 'https://photos.example.com';

describe('isMediaUrl', () => {
  it('knows the files behind the bot check', () => {
    expect(isMediaUrl('/media/AbCd/1-1/1600.avif', ORIGIN)).toBe(true);
    expect(isMediaUrl(`${ORIGIN}/media/AbCd/1-1/1600-hdr.jpeg`, ORIGIN)).toBe(true);
    expect(isMediaUrl('/media/site/logo-3.svg', ORIGIN)).toBe(false);
    expect(isMediaUrl('/media/avatars/ab/cd.webp', ORIGIN)).toBe(false);
    expect(isMediaUrl('https://elsewhere.example/media/AbCd/1-1/1600.jpeg', ORIGIN)).toBe(false);
    expect(isMediaUrl('/a/race', ORIGIN)).toBe(false);
  });
});

function image(url = '/media/k/1-1/1600.jpeg') {
  return { url, reload: vi.fn() };
}

describe('recovery', () => {
  it('solves the check once and loads every failed image again', async () => {
    const solve = vi.fn().mockResolvedValue(true);
    const status = vi.fn().mockResolvedValue(403);
    const recover = recovery({ status, solve });
    const a = image();
    const b = image('/media/k/1-1/2400.jpeg');
    await Promise.all([recover.failed(a), recover.failed(b)]);
    expect(status).toHaveBeenCalledTimes(1);
    expect(solve).toHaveBeenCalledTimes(1);
    expect(a.reload).toHaveBeenCalledOnce();
    expect(b.reload).toHaveBeenCalledOnce();
  });

  it('loads again without solving when the check was solved meanwhile', async () => {
    const solve = vi.fn();
    const recover = recovery({ status: vi.fn().mockResolvedValue(200), solve });
    const a = image();
    await recover.failed(a);
    expect(solve).not.toHaveBeenCalled();
    expect(a.reload).toHaveBeenCalledOnce();
  });

  it('leaves images alone that failed for another reason, or when solving fails', async () => {
    for (const [code, solved] of [
      [404, true],
      [500, true],
      [403, false],
    ] as const) {
      const recover = recovery({
        status: vi.fn().mockResolvedValue(code),
        solve: vi.fn().mockResolvedValue(solved),
      });
      const a = image();
      await recover.failed(a);
      expect(a.reload, `${code} ${solved}`).not.toHaveBeenCalled();
    }
  });

  it('starts a new batch for images failing later', async () => {
    const solve = vi.fn().mockResolvedValue(true);
    const status = vi.fn().mockResolvedValueOnce(403).mockResolvedValueOnce(200);
    const recover = recovery({ status, solve });
    const a = image();
    await recover.failed(a);
    const b = image();
    await recover.failed(b);
    expect(solve).toHaveBeenCalledTimes(1);
    expect(b.reload).toHaveBeenCalledOnce();
  });
});

describe('recoverable', () => {
  const url = '/media/k/1-2/hls/master.m3u8';
  it('solves the check when it is the reason', async () => {
    const solve = vi.fn().mockResolvedValue(true);
    expect(await recoverable(url, { status: vi.fn().mockResolvedValue(403), solve })).toBe(true);
    expect(solve).toHaveBeenCalledOnce();
  });

  it('says whether loading again can work otherwise', async () => {
    const solve = vi.fn();
    const check = (status: () => Promise<number>) => recoverable(url, { status, solve });
    expect(await check(() => Promise.resolve(200))).toBe(true);
    expect(await check(() => Promise.resolve(404))).toBe(false);
    expect(await check(() => Promise.reject(new Error('offline')))).toBe(false);
    expect(solve).not.toHaveBeenCalled();
    expect(
      await recoverable(url, {
        status: () => Promise.resolve(403),
        solve: () => Promise.resolve(false),
      }),
    ).toBe(false);
  });
});
