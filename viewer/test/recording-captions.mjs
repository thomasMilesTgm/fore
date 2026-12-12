import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { gunzipSync } from 'node:zlib';
import { parseRecording } from '../replay.js';

const { hello, frames } = parseRecording(gunzipSync(readFileSync(
  new URL('../recordings/demo.jsonl.gz', import.meta.url))).toString());
const captions = JSON.parse(readFileSync(
  new URL('../recordings/demo.captions.json', import.meta.url)));
const start = frames[0].t;
const humanoid = frame => frame.truth.find(robot => robot.id === 10);
const members = frame => humanoid(frame)?.members;
const cell = frame => humanoid(frame)?.cell;
const delay = frame => frame.views.find(view => view.viewer === 1)?.neighbors[0]?.injected_ms;
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
function transitionTime(read, value, occurrence) {
  const events = frames.filter((frame, i) => i > 0 && read(frames[i - 1]) !== undefined &&
    !same(read(frames[i - 1]), value) && same(read(frame), value));
  assert.ok(events[occurrence - 1], 'recording must contain the named event');
  return events[occurrence - 1].t - start;
}
// The prose is bound to an event and its occurrence, not a guessed timestamp.
const events = [
  [1, members, [0, 1], 2, 'Hand-over: the humanoid joins cell B while still sharing with cell A.'],
  [2, cell, 1, 1, 'The humanoid crosses into B; both cells already hear it.'],
  [3, members, [1], 1, 'Hand-over complete: the humanoid leaves A and keeps publishing in B.'],
  [5, delay, 120, 1, 'arm-a1 now holds incoming states for 120 ms: its neighbours’ cones grow.'],
  [6, members, [0, 1], 5, 'Delay is still on: arm-a1 holds older states as the humanoid joins both cells.'],
  [7, members, [1], 3, 'The humanoid leaves A again. Its hand-over continues while delay is injected.'],
  [8, delay, 0, 1, 'Delay removed: arm-a1’s cones shrink as fresh states arrive.'],
  [9, cell, 1, 4, 'Back in cell B, with both cells listening through the hand-over.'],
];
assert.equal(captions.length, 11, 'review new captions against the recording');
assert.equal(hello.robots.length, 5);
assert.equal(hello.simulated, false);
assert.equal(hello.claim_check, 'golf_displacement');
const final = frames.at(-1).metrics;
assert.equal(final.checked, 2598850);
assert.equal(final.belief_violations, 0);
assert.equal(captions[10].text,
  `Zero certificate failures in ${final.checked.toLocaleString('en-US')} claim checks in this recording.`);
assert.ok(captions[10].t >= frames.at(-1).t - start - 12);
assert.ok(captions[10].t <= frames.at(-1).t - start);
assert.ok(frames.every(frame => frame.metrics.violations === 0));
const MAX_CAPTION_LAG_SECONDS = 0.5;
for (const [index, read, value, occurrence, text] of events) {
  const caption = captions[index];
  assert.equal(caption.text, text, 'review changed prose against its event');
  const eventTime = transitionTime(read, value, occurrence);
  const lag = caption.t - eventTime;
  assert.ok(lag >= 0 && lag <= MAX_CAPTION_LAG_SECONDS,
    `caption at ${caption.t}s must follow its event at ${eventTime}s by at most 0.5s`);
  const frame = frames.findLast(frame => frame.t - start <= caption.t);
  assert.deepEqual(read(frame), value);
  if ([2, 6, 9].includes(index)) assert.deepEqual(members(frame), [0, 1]);
  if ([6, 7].includes(index)) {
    const neighbors = frame.views.find(view => view.viewer === 1).neighbors;
    assert.ok(neighbors.length > 0 && neighbors.every(neighbor => neighbor.injected_ms === 120));
  }
}
console.log('recording captions: all 11 captions checked; 8 event timings passed');
