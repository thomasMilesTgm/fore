import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { gunzipSync } from 'node:zlib';
import { parseRecording } from '../replay.js';

// Optional paths let mutation checks exercise the same assertions on altered inputs.
const { hello, frames } = parseRecording(gunzipSync(readFileSync(
  process.env.JOBS_RECORDING ?? new URL('../recordings/demo.jsonl.gz', import.meta.url))).toString());
const captions = JSON.parse(readFileSync(process.env.JOBS_CAPTIONS ??
  new URL('../recordings/demo.captions.json', import.meta.url)));
const start = frames[0].t;
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
const robot = (f, id) => f.truth.find(r => r.id === id);
const pose = f => robot(f, 10)?.pose;
const phase = f => f.box_event?.phase;
const transitions = frames.filter((f, i) => i && phase(f) !== phase(frames[i - 1]));
// Verify all parcel events, including subsequent uncaptained cycles.
const expected = [
  [0.30, 'Pick', 1], [4.95, 'HeldArm', 1], [9.50, 'Transfer', 1],
  [11.85, 'Falling', 2], [12.70, 'Tray', 2], [19.05, 'HeldHuman', 10],
  [32.95, 'Pick', 10], [37.80, 'HeldArm', 3], [42.35, 'Transfer', 3],
  [44.60, 'Falling', 4], [45.45, 'Tray', 4], [50.65, 'HeldHuman', 10],
  [68.55, 'Pick', 10], [73.45, 'HeldArm', 1], [78.00, 'Transfer', 1],
  [80.35, 'Falling', 2], [81.20, 'Tray', 2], [86.45, 'HeldHuman', 10],
  [100.30, 'Pick', 10], [105.20, 'HeldArm', 3], [109.70, 'Transfer', 3],
  [111.95, 'Falling', 4], [112.75, 'Tray', 4], [118.00, 'HeldHuman', 10],
  [136.00, 'Pick', 10], [140.90, 'HeldArm', 1], [145.45, 'Transfer', 1],
  [147.80, 'Falling', 2], [148.65, 'Tray', 2], [153.90, 'HeldHuman', 10],
];
assert.deepEqual(transitions.map(f => [f.t, phase(f), f.box_event.owner]), expected);
const stops = [];
for (let i = 1; i < frames.length; i++) {
  if (!pose(frames[i]) || !same(pose(frames[i]), pose(frames[i - 1]))) continue;
  const first = i - 1;
  while (i + 1 < frames.length && same(pose(frames[i]), pose(frames[i + 1]))) i++;
  if (frames[i].t - frames[first].t >= 1.5) stops.push([frames[first], frames[i]]);
}
// The y=-1.6 job waits are not clearance stops at a hand-over stance.
const handoffs = stops.filter(([f]) => pose(f).y >= -1.27 && pose(f).y <= -1.23);
assert.deepEqual(handoffs.map(([a, b]) => [a.t, b.t, pose(a).x, pose(a).y]), [
  [30.35, 32.10, 1.85, -1.246], [65.85, 67.70, -2.55, -1.269],
  [97.75, 99.55, 1.85, -1.245], [133.30, 135.15, -2.55, -1.269],
]);
assert.equal(stops.filter(([f]) => pose(f).y === -1.6).length, 5);
const retreats = [];
for (const [i, [stop, end]] of handoffs.entries()) {
  const id = i % 2 === 0 ? 3 : 1;
  const placement = transitions.find(f => f.t > stop.t && phase(f) === 'Pick');
  const pick = transitions.find(f => f.t > placement.t && phase(f) === 'HeldArm');
  assert.equal(pick.box_event.owner, id);
  assert.equal(placement.box_event.cell, id === 3 ? 1 : 0);
  assert.equal(robot(stop, id).joints.joint1, -1.61, 'arm reaches while carrier stops');
  // REACH -> READY turns joint1 from -1.610 toward -0.950, at the same elevation.
  const retreat = frames.find(f => f.t > stop.t && f.t < placement.t &&
    robot(f, id).joints.joint1 > -1.61);
  assert.ok(retreat, 'arm must retreat before placement');
  assert.ok(stop.t < retreat.t && retreat.t < end.t && end.t < placement.t &&
    placement.t < pick.t, 'stop, retreat, placement, then pickup');
  assert.ok(pose(pick).y <= -1.5, 'carrier has stepped away before arm pickup');
  retreats.push(retreat.t);
}
assert.deepEqual(retreats, [31.85, 67.45, 99.30, 134.90]);
const neighbors = f => f.views.find(v => v.viewer === 1)?.neighbors ?? [];
const delay = f => neighbors(f)[0]?.injected_ms;
const delayChanges = frames.filter((f, i) => i && delay(f) !== delay(frames[i - 1]) &&
  delay(frames[i - 1]) !== undefined);
assert.deepEqual(delayChanges.map(f => [f.t, delay(f)]), [[30.7, 120], [61.25, 0]]);
for (const f of frames.filter(f => f.t >= 30.7)) {
  assert.ok(neighbors(f).length > 0);
  assert.ok(neighbors(f).every(n => n.injected_ms === (f.t < 61.25 ? 120 : 0)));
}
assert.equal(hello.robots.length, 5);
assert.equal(hello.simulated, false);
assert.equal(hello.claim_check, 'golf_displacement');
assert.equal(start, 0.263);
assert.equal(frames.length, 3130);
assert.equal(frames.at(-1).t, 156.70);
const final = frames.at(-1).metrics;
for (const key of ['violations', 'belief_violations', 'unchecked', 'invalid', 'dropped']) {
  assert.ok(frames.every(f => f.metrics[key] === 0), key);
}
assert.deepEqual([final.checked, final.cap_passed, final.cap_uncertain, final.belief_passed,
  final.belief_uncertain, final.worst_margin_mm],
[2714396, 2708210, 6186, 2706695, 7701, 0.00012111705820916363]);
const event = (name, occurrence = 0) => transitions.filter(f => phase(f) === name)[occurrence].t;
const relative = t => Number((t - start).toFixed(3));
// Times are bound to observed events. The placement recap waits 0.6 s for caption spacing;
// the view guide and delayed explanation are editorial, and the closing total is a run summary.
const reviewed = [
  [0, 'Five robots on two QNX nodes, recorded. Each owns its twin; no central coordinator.'],
  [relative(event('HeldArm')), 'A1 picks up the parcel and swings it toward A2.'],
  [relative(event('Falling')), 'A2 knocks the parcel off the platform onto the collection tray.'],
  [relative(event('HeldHuman')), 'The humanoid collects the parcel from cell A and carries it to B1.'],
  [24, 'Select a robot to see its view: older news makes wider cones. Unheard robots are fog.'],
  [relative(handoffs[0][0].t + 0.05), 'B1 is reaching into the hand-over spot; the humanoid’s own clearance check stops it short.'],
  [relative(event('Pick', 1) + 0.6), 'B1 has pulled back after seeing it close; the humanoid has placed the parcel and steps away.'],
  [relative(event('HeldArm', 1)), 'B1 picks up the parcel once its own clearance allows.'],
  [46, 'arm-a1 is holding incoming states for 120 ms: in its view, its neighbours’ cones are wider.'],
  [relative(delayChanges[1].t), 'Delay removed: arm-a1 receives fresh states without the injected hold.'],
  [relative(handoffs[1][0].t + 0.05), 'At cell A, the humanoid stops short again: A1 must pull back before placement and pickup.'],
  [152, `Zero certificate failures in ${final.checked.toLocaleString('en-US')} claim checks in this recording.`],
];
assert.deepEqual(captions, reviewed.map(([t, text]) => ({ t, text })));
assert.ok(captions.length <= 12);
captions.slice(1).forEach((c, i) => assert.ok(c.t - captions[i].t >= 3));
assert.ok(captions[8].t + start > delayChanges[0].t &&
  captions[8].t + start < delayChanges[1].t);
assert.ok(captions.at(-1).t <= relative(frames.at(-1).t));
console.log('jobs captions: 12 captions, 30 parcel transitions, 4 ordered hand-offs and metrics checked');
