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
  assert.equal(relative(strike), deaf ? 3.5 : 3.551);
  const address = first(f => robot(f, 21)?.pose.x === 0 && robot(f, 20));
  assert.ok(address.t < strike.t);
  assert.ok(frames.some(f => f.t < strike.t && robot(f, 20)?.joints.left_arm_pitch_joint > 0.3), 'backswing');
  assert.equal(hello.simulated, false);
  assert.equal(hello.claim_check, 'golf_displacement');
  assert.equal(frames.length, deaf ? 204 : 209);
  for (const f of frames) {
    for (const key of ['violations', 'belief_violations', 'unchecked', 'invalid', 'dropped']) {
      assert.equal(f.metrics[key], 0, key);
    }
    assert.deepEqual(f.violations, []);
  }
  const final = frames.at(-1).metrics;
  assert.deepEqual([final.checked, final.cap_passed, final.cap_uncertain,
    final.belief_passed, final.belief_uncertain, final.worst_margin_mm], deaf
    ? [56754, 56754, 0, 56641, 113, 6.351134863121222]
    : [58298, 58298, 0, 58056, 242, 12.198487411491211]);
  let reviewed;
  if (deaf) {
    assert.ok(frames.every(f => !robot(f, 22) || robot(f, 22).pose.y === 0), 'no deaf dodge');
    assert.ok(frames.every(f => !f.views.find(v => v.viewer === 22)?.neighbors.some(n => n.id === 21)), 'target never hears ball');
    const contact = first(f => robot(f, 22)?.joints.fall > 0);
    const bounce = first((f) => f.t > contact.t && robot(f, 21)?.pose.x < robot(contact, 21).pose.x);
    const fallen = first(f => robot(f, 22)?.joints.fall === 1.571);
    assert.ok(strike.t < contact.t && contact.t < bounce.t && bounce.t < fallen.t);
    assert.deepEqual([relative(contact), relative(bounce), relative(fallen)], [4.751, 4.8, 5.8]);
    assert.ok(robot(contact, 21).pose.x > 16.3 && robot(contact, 21).pose.z > 0.9, 'contact near target torso');
    reviewed = [
      [0, 'The golfer addresses the ball. This target does not hear the ball.'],
      [relative(strike), 'The golfer strikes. The ball shares its IMU state on fore, but the target hears nothing from it.'],
      [relative(contact), 'The target is hit. The ball bounces back as the target starts to fall.'],
      [relative(fallen), 'The target has fallen. The claim still holds for every robot that is listening.'],
    ];
  } else {
    const movement = first(f => robot(f, 22)?.pose.y > 0);
    assert.ok(movement.t > strike.t && movement.t - strike.t <= 0.1, 'response within 100 ms');
    assert.equal(relative(movement), 3.6);
    assert.ok(movement.views.find(v => v.viewer === 22)?.neighbors.some(n => n.id === 21 && n.bounded), 'target hears bounded ball cone');
    const pass = first(f => robot(f, 21)?.pose.x >= robot(f, 22)?.pose.x);
    assert.ok(movement.t < pass.t);
    assert.equal(relative(pass), 4.8);
    assert.equal(robot(pass, 22).pose.y, 0.458);
    assert.ok(frames.every(f => !robot(f, 22) || robot(f, 22).joints.fall === 0), 'miss stays upright');
    assert.ok(frames.filter(f => f.t >= strike.t).every((f, i, a) =>
      !i || robot(f, 21).pose.x >= robot(a[i - 1], 21).pose.x), 'ball passes without bouncing back');
    reviewed = [
      [0, 'The golfer addresses the ball. Three robots on two QNX nodes, recorded.'],
      [1.8, 'The ball shares its IMU state on fore; listeners build its trajectory cone.'],
      [relative(movement), 'The golfer strikes. The target hears the ball and sidesteps at once, with clearance for each 40 ms step.'],
      [relative(pass), 'The ball misses: 0.248 m from the target mesh at the closest recorded frame.'],
    ];
  }
  reviewed.push([7.5, `Zero certificate failures in ${final.checked.toLocaleString('en-US')} claim checks in this recording.`]);
  assert.deepEqual(captions, reviewed.map(([t, text]) => ({ t, text })));
  assert.ok(captions.at(-1).t < relative(frames.at(-1)));
  captions.slice(1).forEach((c, i) => assert.ok(c.t > captions[i].t));
  console.log(`${name}: captions, ordered events, reception and all frame violations checked`);
}
