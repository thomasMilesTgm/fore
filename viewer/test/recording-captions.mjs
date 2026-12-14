import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { gunzipSync } from 'node:zlib';
import { parseRecording } from '../replay.js';

const { hello, frames } = parseRecording(gunzipSync(readFileSync(
  new URL('../recordings/figure8.jsonl.gz', import.meta.url))).toString());
const captions = JSON.parse(readFileSync(
  new URL('../recordings/figure8.captions.json', import.meta.url)));
const start = frames[0].t;
// An arm has started to tuck once its base joint leaves the work cycle's fixed 0 rad.
const TUCK_STARTED_RAD = 0.3;
const robot = (frame, id) => frame.truth.find(r => r.id === id);
const pose = frame => robot(frame, 10)?.pose;
const delay = frame => frame.views.find(view => view.viewer === 1)?.neighbors[0]?.injected_ms;
const tucking = id => frame => {
  const arm = robot(frame, id);
  return arm && Math.abs(arm.joints.joint1) > TUCK_STARTED_RAD;
};
// The humanoid is stopped in cell A when its pose repeats exactly there; the startup hold at the
// crossing is not in cell A.
const stoppedInA = (frame, before) => {
  const [now, then] = [pose(frame), pose(before)];
  return Boolean(now && then && now.x < 0 && now.x === then.x && now.y === then.y &&
    now.yaw === then.yaw);
};
// It walks through cell B's gap when it crosses y = 0 on cell B's side.
const crossesB = (frame, before) => {
  const [now, then] = [pose(frame), pose(before)];
  return Boolean(now && then && now.x > 0 && then.y < 0 && now.y >= 0);
};
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
const changes = read => (frame, before) => read(before) !== undefined &&
  !same(read(before), read(frame));
function eventTime(happens, occurrence) {
  const events = frames.filter((frame, i) => i > 0 && happens(frame, frames[i - 1]));
  assert.ok(events[occurrence - 1], 'recording must contain the named event');
  return events[occurrence - 1].t - start;
}
const begins = test => (frame, before) => test(frame, before) &&
  !test(before, frames[Math.max(0, frames.indexOf(before) - 1)]);
const becomes = (read, value) => (frame, before) =>
  changes(read)(frame, before) && same(read(frame), value);
// The prose is bound to an event and its occurrence, not a guessed timestamp.
const events = [
  [1, begins(stoppedInA), 1, 'Cell A’s arms are busy: the humanoid’s own clearance check stops it short of the gap.'],
  [2, becomes(tucking(1), true), 1, 'The arms see it close and tuck away; its clearance opens and it walks through.'],
  [4, becomes(delay, 120), 1, 'arm-a1 now holds incoming states for 120 ms: its neighbours’ cones grow.'],
  [5, becomes(tucking(4), true), 1, 'Cell B’s arms yield early: they tuck before the humanoid arrives.'],
  [6, crossesB, 1, 'The humanoid walks through cell B without slowing.'],
  [7, becomes(delay, 0), 1, 'Delay removed: arm-a1’s cones shrink as fresh states arrive.'],
  [8, begins(stoppedInA), 2, 'Lap two: the humanoid waits at cell A again until the arms make way.'],
  [9, becomes(tucking(3), true), 2, 'Each robot decides from its own view; no message tells another to move.'],
];
assert.equal(captions.length, 11, 'review new captions against the recording');
assert.equal(hello.robots.length, 5);
assert.equal(hello.simulated, false);
assert.equal(hello.claim_check, 'golf_displacement');
const final = frames.at(-1).metrics;
assert.equal(final.checked, 2695886);
assert.equal(final.belief_violations, 0);
assert.equal(captions[10].text,
  `Zero certificate failures in ${final.checked.toLocaleString('en-US')} claim checks in this recording.`);
assert.ok(captions[10].t >= frames.at(-1).t - start - 12);
assert.ok(captions[10].t <= frames.at(-1).t - start);
assert.ok(frames.every(frame => frame.metrics.violations === 0));
const MAX_CAPTION_LAG_SECONDS = 0.5;
for (const [index, happens, occurrence, text] of events) {
  const caption = captions[index];
  assert.equal(caption.text, text, 'review changed prose against its event');
  const time = eventTime(happens, occurrence);
  const lag = caption.t - time;
  assert.ok(lag >= 0 && lag <= MAX_CAPTION_LAG_SECONDS,
    `caption at ${caption.t}s must follow its event at ${time}s by at most 0.5s`);
}
// Every caption's words, and the untimed captions' times, are fixed: a change is reviewed here.
assert.deepEqual(captions.map(caption => caption.text), [
  'Five robots on two QNX nodes, recorded. Each owns its twin; no central coordinator.',
  ...events.slice(0, 2).map(event => event[3]),
  'Select a robot to see its view: older news makes wider cones. Unheard robots are fog.',
  ...events.slice(2).map(event => event[3]),
  `Zero certificate failures in ${final.checked.toLocaleString('en-US')} claim checks in this recording.`,
]);
assert.deepEqual([captions[0].t, captions[3].t], [0, 30]);
const at = time => frames.findLast(frame => frame.t - start <= time);
// It walks through cell A's gap when it crosses y = 0 on cell A's side.
const crossesA = (frame, before) => {
  const [now, then] = [pose(frame), pose(before)];
  return Boolean(now && then && now.x < 0 && then.y < 0 && now.y >= 0);
};
for (const lap of [1, 2]) {
  // Cell A: the humanoid stops first, then both arms tuck, then it walks through.
  const stopped = eventTime(begins(stoppedInA), lap === 1 ? 1 : 2);
  const throughA = eventTime(crossesA, lap);
  for (const arm of [1, 2]) {
    const tuck = eventTime(becomes(tucking(arm), true), lap);
    assert.ok(stopped < tuck && tuck < throughA, `cell A arm ${arm}, lap ${lap}`);
  }
  // Cell B: both arms tuck before it arrives, and it never stops from then until it is through.
  const throughB = eventTime(crossesB, lap);
  const tucks = [3, 4].map(arm => eventTime(becomes(tucking(arm), true), lap));
  tucks.forEach((tuck, i) => assert.ok(tuck < throughB, `cell B arm ${i + 3}, lap ${lap}`));
  const window = frames.filter(frame => frame.t - start >= Math.min(...tucks) &&
    frame.t - start <= throughB + 1);
  window.slice(1).forEach((frame, i) => assert.ok(!same(pose(frame), pose(window[i])),
    `the humanoid moves through cell B at ${frame.t - start}s, lap ${lap}`));
}
// Delay is on for every arm-a1 neighbour while captions 5 and 6 describe cell B, and off before
// lap two reaches cell A.
for (const index of [5, 6]) {
  const neighbors = at(captions[index].t).views.find(view => view.viewer === 1).neighbors;
  assert.ok(neighbors.length > 0 && neighbors.every(neighbor => neighbor.injected_ms === 120));
}
assert.ok(eventTime(becomes(delay, 0), 1) < captions[8].t);
console.log(`recording captions: all ${captions.length} captions checked; ${events.length} event timings passed`);
