// SPDX-License-Identifier: Apache-2.0
// Reading a request and refusing it, the same for the relay and the account.
export class HttpFailure extends Error {
  constructor(public status: number, message: string) { super(message); }
}
export function failure(status: number, error: string): Response {
  return Response.json({ error }, { status, headers: { 'cache-control': 'no-store' } });
}

/** Buffer before the OAuth library or application parser. Never let a partial
 * or indefinitely streaming body hold storage/auth work open.
 */
export async function boundedRequest(request: Request, limit: number): Promise<Request> {
  const length = request.headers.get('content-length');
  if (length !== null && (!/^\d+$/.test(length) || Number(length) > limit)) throw new HttpFailure(413, 'Request too large');
  if (!request.body) return request;
  const reader = request.body.getReader();
  const deadline = AbortSignal.any([request.signal, AbortSignal.timeout(5000)]);
  const cancel = () => { void reader.cancel().catch(() => {}); };
  deadline.addEventListener('abort', cancel, { once: true });
  const chunks: Uint8Array[] = [];
  let size = 0;
  try {
    while (true) {
      if (deadline.aborted) throw new HttpFailure(408, 'Request timed out');
      const { value, done } = await reader.read();
      if (deadline.aborted) throw new HttpFailure(408, 'Request timed out');
      if (done) break;
      size += value.byteLength;
      if (size > limit) throw new HttpFailure(413, 'Request too large');
      chunks.push(value);
    }
  } finally {
    deadline.removeEventListener('abort', cancel);
    await reader.cancel().catch(() => {});
    reader.releaseLock();
  }
  const bytes = new Uint8Array(size);
  let offset = 0;
  for (const chunk of chunks) { bytes.set(chunk, offset); offset += chunk.byteLength; }
  return new Request(request, { body: bytes });
}

export async function jsonObject(request: Request): Promise<Record<string, unknown>> {
  if (request.headers.get('content-type')?.split(';')[0].trim() !== 'application/json') {
    throw new HttpFailure(415, 'JSON required');
  }
  let value;
  try { value = await request.json(); } catch { throw new HttpFailure(400, 'Invalid JSON'); }
  if (!value || typeof value !== 'object' || Array.isArray(value)) throw new HttpFailure(400, 'JSON object required');
  return value as Record<string, unknown>;
}
