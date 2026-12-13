import assert from 'node:assert/strict';
import { download } from '../download.js';
const original = globalThis.fetch;
try {
  let release;
  const gate = new Promise(resolve => { release = resolve; });
  globalThis.fetch = async () => new Response(new ReadableStream({
    async start(controller) {
      controller.enqueue(new Uint8Array([1, 2]));
      await gate;
      controller.enqueue(new Uint8Array([3]));
      controller.close();
    },
  }));
  const progress = [];
  const bytes = await download('test', (chunk, received) => {
    progress.push([chunk, received]);
    if (received === 2) release();
  });
  assert.deepEqual(progress, [[2, 2], [1, 3]]);
  assert.deepEqual([...bytes], [1, 2, 3]);
  globalThis.fetch = async () => new Response('', { status: 404 });
  await assert.rejects(download('missing', () => {}), /Fetch 404/);
} finally { globalThis.fetch = original; }
console.log('Download: byte progress arrives before completion; HTTP errors propagate');
