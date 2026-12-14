import assert from 'node:assert/strict';
import { test } from 'node:test';
import { registerHooks } from 'node:module';
import { Group } from 'three';

// Substitute only the renderer boundary; exercise the actual Robots lifecycle and Three objects.
const runtime = new URL('../runtime.js', import.meta.url).href;
const hooks = registerHooks({
  load(url, context, next) {
    if (url === runtime) return { format: 'module', shortCircuit: true,
      source: 'export const cinema = globalThis.robotTestCinema;' };
    return next(url, context);
  },
});
let gate, loads = 0, created = 0, freed = 0;
const models = new Set();
globalThis.robotTestCinema = {
  async load() {
    loads++;
    if (gate) { const wait = gate; gate = null; await wait; }
    const model = {
      name: `model-${loads}`, hidden: false,
      traverse(visit) { visit({ part: {}, parent: { name: 'base' }, path: 'base/body' }); },
      setPlacements(paths, matrices) { this.matrix = Array.from(matrices); },
      remove() { assert.equal(models.delete(this), true, 'assembly removed exactly once'); },
    };
    models.add(model);
    return model;
  },
  tree: { setModelInfo() {} },
  setDisplayLayer() {},
};
const { Robots } = await import('../robots.js');
hooks.deregister();
const infos = [1, 2].map(id => ({ id, name: `robot-${id}`, model: 'rebot_arm', cell: 0 }));
const template = {
  visual: new Uint8Array(), collision: new Uint8Array(), links: [{ name: 'base' }],
  joints: [{ name: 'joint', kind: 'revolute' }],
  robot: { pose() {
    created++;
    const matrices = new Float64Array(16);
    return {
      update(positions) { matrices[12] = positions[0]; },
      placements() { return matrices; },
      free() { freed++; },
    };
  } },
};
const frame = (angle, missing = false) => ({
  truthById: new Map(infos.map(info => [info.id, {
    pose: { x: 0, y: 0, z: 0, yaw: 0 },
    joints: missing && info.id === 1 ? {} : { joint: angle }, cell: 0,
  }])),
  twinsById: new Map(infos.map(info => [info.id, {
    capsules: [{ a: [0, 0, 0], b: [0, 0, 1], radius: 0.1 }],
  }])),
});

for (const pendingLoad of [1, 2]) test(`reconnect during assembly load ${pendingLoad}`, async () => {
  loads = created = freed = 0;
  const world = new Group(), failures = [];
  const robots = new Robots(world, (...args) => failures.push(args));
  robots.reset(infos);
  let release;
  const blocked = new Promise(resolve => { release = resolve; });
  if (pendingLoad === 1) gate = blocked;
  const loading = robots.install('rebot_arm', template);
  if (pendingLoad === 2) {
    gate = blocked;
    await Promise.resolve();
  }
  assert.equal(loads, pendingLoad);
  robots.reset(infos);
  release();
  await loading;
  assert.equal(models.size, 0);
  assert.equal(created, 0);
  assert.equal(freed, 0);
  await robots.install('rebot_arm', template);
  assert.equal(loads, pendingLoad + 4);
  assert.equal(models.size, 4);
  assert.equal(created, 2);
  assert.equal(world.children.length, 6);
  robots.reset([]);
  assert.equal(models.size, 0);
  assert.equal(freed, 2);
  assert.equal(world.children.length, 0);
  assert.deepEqual(failures, []);
});

test('reconnect after readiness frees old poses and assemblies; joint failure stays local', async () => {
  loads = created = freed = 0;
  const world = new Group(), failures = [];
  const robots = new Robots(world, (robot, reason) => failures.push([robot.id, reason]));
  robots.reset(infos);
  await robots.install('rebot_arm', template);
  robots.pose(frame(0), frame(0), 1);
  assert.equal(models.size, 4);
  assert.equal(created, 2);
  robots.reset(infos);
  assert.equal(models.size, 0);
  assert.equal(freed, 2);
  await robots.install('rebot_arm', template);
  assert.equal(loads, 8);
  assert.equal(models.size, 4);
  assert.equal(created, 4);
  assert.equal(created - freed, 2);
  robots.pose(frame(0), frame(0), 1);
  const moving = robots.list[1];
  const previous = moving.visual.matrix.slice();
  robots.pose(frame(0), frame(0.1, true), 1);
  assert.deepEqual(robots.list.map(r => r.capsuleOnly), [true, false]);
  assert.deepEqual(robots.list.map(r => r.published.visible), [true, false]);
  assert.equal(robots.list[0].published.children.length, 3);
  assert.equal(robots.list[0].visual.hidden, true);
  assert.equal(robots.list[0].collision.hidden, true);
  assert.equal(moving.visual.hidden, false);
  assert.deepEqual(failures, [[1, 'Missing or invalid joint: joint']]);
  assert.equal(robots.list[0].failure, failures[0][1]);
  assert.notDeepEqual(moving.visual.matrix, previous);
  const next = moving.visual.matrix.slice();
  robots.pose(frame(0.1, true), frame(0.2, true), 1);
  assert.notDeepEqual(moving.visual.matrix, next);
  assert.equal(failures.length, 1);
  robots.reset([]);
  assert.equal(models.size, 0);
  assert.equal(freed, 4);
  assert.equal(world.children.length, 0);
});

for (const meshes of [false, true]) test(`raised arm picking with meshes=${meshes}`, async () => {
  const { Raycaster, Vector3 } = await import('three');
  const world = new Group();
  const robots = new Robots(world, () => {});
  robots.reset(infos.slice(0, 1));
  if (meshes) await robots.install('rebot_arm', template);
  const raised = frame(0);
  raised.truthById.get(1).pose.z = 1.1;
  robots.pose(raised, raised, 1);
  const robot = robots.list[0];
  assert.equal(robot.handle.position.z, 1.1 + robot.height / 2);
  assert.deepEqual(robot.shadowProxy.position, robot.handle.position);
  world.updateMatrixWorld(true);
  const ray = new Raycaster(new Vector3(0, -3, robot.handle.position.z), new Vector3(0, 1, 0));
  assert.equal(robots.pick(ray), robot.id, 'raised handle selects the robot');
  robots.reset([]);
});
