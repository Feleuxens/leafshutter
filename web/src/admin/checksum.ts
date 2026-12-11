// SHA-256 of files in the browser, so the uploader can skip files the album
// already has before sending them. The server compares the same checksum of
// the original bytes. hash-wasm reads the file in pieces, so a video of
// several gigabytes needs no more memory than one piece; the browser's own
// `crypto.subtle` would need the whole file at once.

/** Bytes read at a time. */
const PIECE = 8 * 1024 * 1024;

/** The file's SHA-256 as 64 lowercase hexadecimal digits. */
export async function sha256(file: Blob, piece = PIECE): Promise<string> {
  // Loaded on first use: only the uploader needs it.
  const { createSHA256 } = await import('hash-wasm');
  const hasher = await createSHA256();
  hasher.init();
  for (let offset = 0; offset < file.size; offset += piece) {
    hasher.update(new Uint8Array(await file.slice(offset, offset + piece).arrayBuffer()));
  }
  return hasher.digest('hex');
}
