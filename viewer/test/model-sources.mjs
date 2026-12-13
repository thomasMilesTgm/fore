import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { MODEL_SOURCES, modelSource } from '../model-sources.js';
const script = await readFile(new URL('../../scripts/fetch-models', import.meta.url), 'utf8');
for (const [name, source] of Object.entries(MODEL_SOURCES)) {
  const revision = source.remote.split('/')[5];
  assert.ok(script.includes(revision), `${name} revision matches fetch-models`);
  const requests = [];
  const result = await modelSource(name, 'https://example.test/fore/', async url => {
    requests.push(url);
    return { ok: requests.length > 1, text: async () => '<robot name="test" />' };
  });
  assert.equal(requests[0], `https://example.test/fore/models/${name}/${source.path}`);
  assert.equal(result.url, new URL(source.path, source.remote).href);
  assert.ok(new URL('../meshes/link.STL', result.url).href.startsWith(source.remote));
  const local = await modelSource(name, 'http://localhost:18523/', async url => {
    assert.ok(url.startsWith('http://localhost:18523/models/'));
    return { ok: true, text: async () => '<robot />' };
  });
  assert.ok(local.url.startsWith('http://localhost:18523/'));
}
await assert.rejects(modelSource('rpo', 'https://example.test/fore/', async () => {
  throw new Error('offline');
}));
console.log('model sources: 13 assertions passed');
await assert.rejects(modelSource('rpo', 'https://example.test/', async () =>
  new Response('', { status: 503 })), {
  message: 'URDF: Fetch 503: raw.githubusercontent.com',
});
const offline = new Error('offline');
await assert.rejects(modelSource('rpo', 'https://example.test/', async () => {
  throw offline;
}), error => {
  assert.equal(error.message, 'URDF: Download raw.githubusercontent.com: offline');
  assert.equal(error.cause.cause, offline);
  return true;
});
