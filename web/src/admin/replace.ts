// Replacing a photo or video with a new file (#35): one resumable upload
// that names the item instead of an album. The server checks the file like
// a new upload; the item keeps its current version until the new one is
// processed.
import * as tus from 'tus-js-client';

import { csrf } from '../api/browser';
import type { components } from '../api/schema';
import { removalParam, type Removal } from './metadata';
import { noticeFrom, type Notice } from '../lib/notice';

export type UploadResult = components['schemas']['UploadResult'];

/** The tus metadata of a replacement upload. */
export function replacementMetadata(
  file: Pick<File, 'name' | 'type' | 'lastModified'>,
  item: string,
  remove: readonly Removal[],
): Record<string, string> {
  const metadata: Record<string, string> = {
    replace: item,
    filename: file.name,
    filetype: file.type,
    lastModified: String(file.lastModified),
  };
  if (remove.length > 0) metadata.removeMetadata = removalParam([...remove]);
  return metadata;
}

/** Uploads `file` as the replacement of `item`. Resolves with the server's
 * result, or rejects with the notice of a refusal or network failure. */
export async function uploadReplacement(
  file: File,
  item: string,
  remove: readonly Removal[],
  onProgress: (share: number) => void,
): Promise<UploadResult> {
  const token = await csrf();
  return new Promise((resolve, reject) => {
    const upload = new tus.Upload(file, {
      endpoint: '/upload/',
      metadata: replacementMetadata(file, item, remove),
      headers: { 'X-CSRF-Token': token },
      chunkSize: 32 * 1024 * 1024,
      retryDelays: [0, 1000, 3000, 5000, 10000],
      onShouldRetry(error) {
        const status = error.originalResponse?.getStatus() ?? 0;
        return status === 0 || status === 409 || status === 423 || status >= 500;
      },
      onProgress(sent, total) {
        onProgress(total > 0 ? sent / total : 0);
      },
      onSuccess(payload) {
        try {
          resolve(JSON.parse(payload.lastResponse.getBody()) as UploadResult);
        } catch {
          reject({ message: '' } satisfies Notice);
        }
      },
      onError(error) {
        const body = (error as tus.DetailedError).originalResponse?.getBody();
        reject(noticeFrom(body) ?? ({ message: '' } satisfies Notice));
      },
    });
    upload.start();
  });
}
