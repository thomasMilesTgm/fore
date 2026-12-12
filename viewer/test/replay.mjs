import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { gzipSync } from 'node:zlib';
import { parseRecording, Playback, playRecording } from '../replay.js';
const fixture = JSON.parse(readFileSync(new URL('../../src/bridge/recording-fixture.json', import.meta.url)));
const { hello } = fixture;
const frames = [4, 4.125, 4.375].map(t => ({ ...structuredClone(fixture.frame), t }));
const encode = (hello, frames) => [JSON.stringify({ hello }), ...frames.map(JSON.stringify)].join('\n') + '\n';
const text = encode(hello, frames);
assert.deepEqual(parseRecording(text), { hello, frames });
const p = new Playback(parseRecording(text));
assert.deepEqual(p.frame(), frames[0]);
p.seek(0.375); assert.deepEqual(p.frame(), frames[2]);
p.seek(0); p.playing = false; p.advance(5); assert.equal(p.time, 0);
p.playing = true; p.speed = 2; p.advance(0.0625); assert.deepEqual(p.frame(), frames[1]);
p.seek(0.375); p.advance(0.125); assert.deepEqual(p.frame(), frames[0]);
assert.throws(() => parseRecording(''), /JSON/);
assert.throws(() => parseRecording(JSON.stringify({hello})), /increasing/);
assert.throws(() => parseRecording(text + JSON.stringify(frames[0])), /increasing/);
// Binary-exact times let these assertions detect cadence or speed errors without tolerances.
for (const speed of [0.5, 1, 2]) {
  p.seek(0); p.speed = speed; p.advance(0.0625 / speed);
  assert.deepEqual(p.sample(), { from: frames[0], to: frames[1], alpha: 0.5 });
  p.seek(0.125); p.advance(0.1875 / speed);
  assert.deepEqual(p.sample(), { from: frames[1], to: frames[2], alpha: 0.75 });
}
p.playing = false; p.advance(100); assert.equal(p.sample().alpha, 0.75);
p.seek(p.duration); assert.equal(p.sample().alpha, 0);
const paths = ['truth.0.pose.x', 'truth.0.joints', 'truth.0.members',
  'twins.0.capsules.0.a', 'twins.0.capsules.0.radius', 'views.0.viewer',
  'views.0.neighbors', 'views.0.neighbors.0.age_ms', 'views.0.neighbors.0.bounded', 'metrics.checked', 'violations.0.last_t'];
for (const path of paths) {
  const broken = structuredClone(frames);
  const keys = path.split('.'), key = keys.pop();
  keys.reduce((v, key) => v[key], broken[1])[key] = null;
  assert.throws(() => parseRecording(encode(hello, broken)), /Invalid frame 2/);
}
for (const bad of [null, {}, { ...frames[1], views: [{}] }, { ...frames[1], metrics: [] }]) {
  assert.throws(() => parseRecording(encode(hello, [frames[0], bad])), /Invalid frame 2/);
}
assert.throws(() => parseRecording(encode({robots: []}, frames)), /valid hello/);
assert.throws(() => parseRecording(encode(hello, [frames[0]]) + '{'), /Invalid frame 2/);
globalThis.MutationObserver = class {
  constructor(callback) { this.callback = callback; }
  observe(element) { element.changed = this.callback; }
  disconnect() {}
};
// Drive asynchronous playback and seek errors with explicit animation timestamps.
for (const failure of ['tick', 'seek']) {
  const elements = new Map();
  globalThis.document = { getElementById(id) {
    if (!elements.has(id)) elements.set(id, { style: {} });
    return elements.get(id);
  } };
  const queue = [];
  globalThis.requestAnimationFrame = fn => queue.push(fn);
  globalThis.location = { href: 'http://localhost/fore/' };
  globalThis.fetch = async () => new Response(gzipSync(text));
  const errors = [];
  let calls = 0;
  await playRecording('fixture', {
    onHello() {}, onPosition() {}, onSeek() {},
    onFrame() { if (++calls === 2) throw new Error('broken renderer'); },
    onReplayError(error) { errors.push(error.message); },
  });
  if (failure === 'tick') { queue.shift()(0); queue.shift()(125); }
  else { elements.get('replay-time').value = 0.125; elements.get('replay-time').oninput(); }
  assert.deepEqual(errors, ['Recording frame 2: broken renderer']);
  assert.equal(elements.get('replay-play').disabled, true);
  while (queue.length) queue.shift()(1000);
  assert.equal(calls, 2);
}
// Opening the intro suspends advancement without changing the play/pause choice.
const elements = new Map();
globalThis.document = { getElementById(id) {
  if (!elements.has(id)) elements.set(id, { style: {}, open: id === 'intro' });
  return elements.get(id);
} };
const queue = [];
globalThis.requestAnimationFrame = fn => queue.push(fn);
await playRecording('fixture', {
  onHello() {}, onPosition() {}, onSeek() {}, onFrame() {},
  onReplayError(error) { throw error; },
});
const intro = elements.get('intro');
const time = () => Number(elements.get('replay-time').value);
const tick = now => queue.shift()(now);
tick(0); tick(5000); assert.equal(time(), 0);
intro.open = false; intro.changed();
tick(6000); assert.equal(time(), 0);
tick(6125); assert.equal(time(), 0.125);
elements.get('replay-play').onclick();
intro.open = true; intro.changed(); tick(7000);
intro.open = false; intro.changed(); tick(8000); tick(9000);
assert.equal(time(), 0.125);
elements.get('replay-play').onclick(); tick(9125);
assert.equal(time(), 0.25);
console.log('replay: 45 assertions passed');

// New frames omit the legacy centre-line metric and identify the displacement certificate.
const golfHello = { ...hello, claim_check: 'golf_displacement' };
const golfFrames = structuredClone(frames);
for (const frame of golfFrames) delete frame.metrics.centre_line_violations;
assert.deepEqual(parseRecording(encode(golfHello, golfFrames)), { hello: golfHello, frames: golfFrames });
assert.throws(() => parseRecording(encode({ ...hello, claim_check: 'unknown' }, frames)));
