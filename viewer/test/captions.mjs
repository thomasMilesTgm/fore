import assert from 'node:assert/strict';
import { captionAt, loadCaptions } from '../captions.js';
const captions = [{ t: 2, text: 'Join B' }, { t: 8, text: 'Leave A' }];
assert.deepEqual(captionAt(captions, 0), { text: '', opacity: 0 });
assert.deepEqual(captionAt(captions, 2), { text: 'Join B', opacity: 1 });
assert.deepEqual(captionAt(captions, 7.5), { text: 'Join B', opacity: 0.5 });
assert.deepEqual(captionAt(captions, 8), { text: 'Leave A', opacity: 1 });
assert.deepEqual(captionAt(captions, 20), { text: '', opacity: 0 });
// Seeking backward and looping must not leave the later caption on screen.
assert.deepEqual(captionAt(captions, 3), { text: 'Join B', opacity: 1 });
assert.deepEqual(captionAt(captions, 0), { text: '', opacity: 0 });
globalThis.location = { href: 'http://localhost/fore/' };
let requested;
globalThis.fetch = async url => { requested = String(url); return Response.json(captions); };
assert.deepEqual(await loadCaptions('recordings/demo.jsonl.gz'), captions);
assert.equal(requested, 'http://localhost/fore/recordings/demo.captions.json');
for (const data of [[{ t: -1, text: 'Bad' }], [...captions].reverse(), [{ t: 0, text: null }]]) {
  globalThis.fetch = async () => Response.json(data);
  assert.deepEqual(await loadCaptions('demo.jsonl.gz'), []);
}
globalThis.fetch = async () => new Response('', { status: 404 });
assert.deepEqual(await loadCaptions('demo.jsonl.gz'), []);
globalThis.fetch = async () => { throw Error('offline'); };
assert.deepEqual(await loadCaptions('demo.jsonl.gz'), []);
console.log('captions: 14 assertions passed');
