import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { gunzipSync } from 'node:zlib';
import { parseRecording } from '../replay.js';

export function checkGolf(name) {
  const { hello, frames } = parseRecording(gunzipSync(readFileSync(
    process.env.GOLF_RECORDING ?? new URL(`../recordings/${name}.jsonl.gz`, import.meta.url))).toString());
  const captions = JSON.parse(readFileSync(process.env.GOLF_CAPTIONS ??
    new URL(`../recordings/${name}.captions.json`, import.meta.url)));
  const deaf = name === 'fore-deaf';
  const robot = (f, id) => f.truth.find(r => r.id === id);
  const relative = f => Number((f.t - frames[0].t).toFixed(3));
  const first = predicate => {
    const frame = frames.find(predicate);
    assert.ok(frame, 'required recording event exists');
    return frame;
  };
  const strike = first(f => robot(f, 21)?.pose.x > 0.1);
  assert.equal(relative(strike), 3.55);
  const address = first(f => robot(f, 21)?.pose.x === 0 && robot(f, 20));
  assert.ok(address.t < strike.t);
  assert.ok(frames.some(f => f.t < strike.t && robot(f, 20)?.joints.left_arm_pitch_joint > 0.3), 'backswing');
  assert.equal(hello.simulated, false);
  assert.equal(hello.claim_check, 'golf_displacement');
  assert.equal(frames.length, deaf ? 204 : 208);
  for (const f of frames) {
    for (const key of ['violations', 'belief_violations', 'unchecked', 'invalid', 'dropped']) {
      assert.equal(f.metrics[key], 0, key);
    }
    assert.deepEqual(f.violations, []);
  }
  const final = frames.at(-1).metrics;
  assert.deepEqual([final.checked, final.cap_passed, final.cap_uncertain,
    final.belief_passed, final.belief_uncertain, final.worst_margin_mm], deaf
    ? [56411, 56411, 0, 56300, 111, 7.475714928596999]
    : [57958, 57958, 0, 57716, 242, 7.456033802354822]);
  assert.equal(relative(frames.at(-1)), deaf ? 10.15 : 10.35);
  assert.equal(frames[0].metrics.checked, deaf ? 4397 : 4402);
  const cone = (f, viewer) => f.views.find(v => v.viewer === viewer)?.neighbors.find(n => n.id === 21)?.trajectory_cone;
  assert.equal(cone(strike, 20).samples.length, deaf ? 57 : 56);
  assert.equal(cone(strike, 22)?.samples.length, deaf ? undefined : 56);
  const owners = new Set();
  for (const f of frames) for (const v of f.views) for (const n of v.neighbors) {
    if (!n.trajectory_cone) continue;
    owners.add(v.viewer);
    assert.equal(n.id, 21);
    assert.equal(n.bounded, true);
    assert.equal(n.trajectory_cone.end, 'ground');
    assert.ok(n.trajectory_cone.samples.length >= 2 && n.trajectory_cone.samples.length <= (deaf ? 57 : 56));
  }
  assert.deepEqual([...owners].sort(), deaf ? [20] : [20, 22]);
  if (!deaf) {
    const encounter = first(f => relative(f) === 4.75);
    assert.deepEqual(cone(encounter, 22).samples[0], [0.041, 16.396, 0, 1.045, 0.029]);
  }
  let reviewed;
  if (deaf) {
    assert.ok(frames.every(f => !robot(f, 22) || robot(f, 22).pose.y === 0), 'no deaf dodge');
    assert.ok(frames.every(f => !f.views.find(v => v.viewer === 22)?.neighbors.some(n => n.id === 21)), 'target never hears ball');
    const contact = first(f => robot(f, 22)?.joints.fall > 0);
    const bounce = first((f) => f.t > contact.t && robot(f, 21)?.pose.x < robot(contact, 21).pose.x);
    const fallen = first(f => robot(f, 22)?.joints.fall === 1.571);
    assert.ok(strike.t < contact.t && contact.t < bounce.t && bounce.t < fallen.t);
    assert.deepEqual([relative(contact), relative(bounce), relative(fallen)], [4.8, 4.85, 5.85]);
    assert.ok(robot(contact, 21).pose.x > 16.3 && robot(contact, 21).pose.z > 0.9, 'contact near target torso');
    reviewed = [
      [0, 'The golfer addresses the ball. This target does not hear the ball.'],
      [relative(strike), 'The golfer strikes. Only the golfer holds the ball’s trajectory cone; the deaf target has none. Select the golfer to see it.'],
      [relative(contact), 'The target is hit. The ball bounces back as the target starts to fall.'],
      [relative(fallen), 'The target has fallen. The claim still holds for every robot that is listening.'],
    ];
  } else {
    const movement = first(f => robot(f, 22)?.pose.y > 0);
    assert.ok(movement.t >= strike.t && movement.t - strike.t <= 0.1, 'response within 100 ms');
    assert.equal(relative(movement), 3.55);
    assert.ok(movement.views.find(v => v.viewer === 22)?.neighbors.some(n => n.id === 21 && n.bounded), 'target hears bounded ball cone');
    const pass = first(f => robot(f, 21)?.pose.x >= robot(f, 22)?.pose.x);
    assert.ok(movement.t < pass.t);
    assert.equal(relative(pass), 4.8);
    assert.equal(robot(pass, 22).pose.y, 0.45);
    assert.ok(frames.every(f => !robot(f, 22) || robot(f, 22).joints.fall === 0), 'miss stays upright');
    assert.ok(frames.filter(f => f.t >= strike.t).every((f, i, a) =>
      !i || robot(f, 21).pose.x >= robot(a[i - 1], 21).pose.x), 'ball passes without bouncing back');
    reviewed = [
      [0, 'The golfer addresses the ball. Three robots on two QNX nodes, recorded.'],
      [1.8, 'The ball shares its IMU state on fore; listeners build its trajectory cone.'],
      [relative(movement), 'The golfer strikes. The ball’s trajectory cone in the target’s view covers its position, so it steps out, with clearance for each 40 ms step.'],
      [4.75, 'The ball misses: 0.253 m from the target mesh at the closest recorded frame.'],
    ];
  }
  reviewed.push([7.5, `Zero certificate failures in ${final.checked.toLocaleString('en-US')} claim checks in this recording.`]);
  assert.deepEqual(captions, reviewed.map(([t, text]) => ({ t, text })));
  assert.ok(captions.at(-1).t < relative(frames.at(-1)));
  captions.slice(1).forEach((c, i) => assert.ok(c.t > captions[i].t));
  console.log(`${name}: captions, ordered events, reception and all frame violations checked`);
}
