// Counts response-body bytes as they arrive; Content-Length may be absent or encoded.
export async function download(url, progress) {
  const response = await fetchResponse(url);
  const reader = response.body.getReader(), chunks = [];
  let received = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    chunks.push(value);
    received += value.length;
    progress(value.length, received);
  }
  const bytes = new Uint8Array(received);
  let offset = 0;
  for (const chunk of chunks) { bytes.set(chunk, offset); offset += chunk.length; }
  return bytes;
}

export async function fetchResponse(url, fetcher = fetch, timeout = 120000) {
  const host = new URL(url, 'http://localhost').host;
  let response;
  try { response = await fetcher(url, { signal: AbortSignal.timeout(timeout) }); }
  catch (cause) { throw new Error(`Download ${host}: ${cause.message}`, { cause }); }
  if (!response.ok) throw new Error(`Fetch ${response.status}: ${host}`);
  return response;
}
