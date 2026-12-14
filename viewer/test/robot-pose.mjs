import assert from 'node:assert/strict';
import { test } from 'node:test';
import { poseInputs, useCapsules } from '../robot-pose.js';

test('maps independent joints by name and converts metres and radians', () => {
  const joints = [{ name: 'slide', kind: 'prismatic' }, { name: 'turn', kind: 'revolute' }];
  const a = { joints: { turn: 0, slide: 0.125, mimic: 100 }, pose: { x: 1, y: 2, z: 3, yaw: 0 } };
  const b = { joints: { mimic: -100, turn: Math.PI, slide: 0.375 },
    pose: { x: 3, y: 4, z: 5, yaw: Math.PI } };
  const positions = new Float64Array(2), base = new Float64Array(4);
  poseInputs(joints, a, b, 0.5, positions, base);
  assert.deepEqual([...positions], [250, 90]);
  assert.deepEqual([...base], [2000, 3000, 4000, 90]);
  delete b.joints.slide;
  assert.throws(() => poseInputs(joints, a, b, 1, positions, base), /Missing or invalid joint: slide/);
});

test('base yaw crosses the wrap by the short arc', () => {
  const pose = { x: 0, y: 0, z: 0 };
  const base = new Float64Array(4);
  poseInputs([], { joints: {}, pose: { ...pose, yaw: Math.PI * 0.75 } },
    { joints: {}, pose: { ...pose, yaw: -Math.PI * 0.75 } }, 0.5, new Float64Array(), base);
  assert.equal(base[3], 180);
});

test('a failed import or pose hides assemblies and reports the capsule fallback reason', () => {
  const robot = { visual: { hidden: false }, collision: { hidden: false } };
  const reports = [];
  useCapsules(robot, Error('joint elbow is outside limits'), (_, reason) => reports.push(reason));
  assert.equal(robot.capsuleOnly, true);
  assert.equal(robot.visual.hidden, true);
  assert.equal(robot.collision.hidden, true);
  assert.deepEqual(reports, ['joint elbow is outside limits']);
});

test('rounded fall stop remains at 90 degrees without hiding larger errors', () => {
  const frame = { joints: { fall: 1.571 }, pose: { x: 0, y: 0, z: 0, yaw: 0 } };
  const positions = new Float64Array(1), base = new Float64Array(4);
  const joints = [{ name: 'fall', kind: 'revolute' }];
  poseInputs(joints, frame, frame, 1, positions, base);
  assert.equal(positions[0], 90);
  frame.joints.fall = 1.58;
  poseInputs(joints, frame, frame, 1, positions, base);
  assert.ok(positions[0] > 90, 'out-of-range input remains visible to kernel validation');
});
