import assert from 'node:assert/strict';
import { test } from 'node:test';
import { placementTargets, place } from '../assembly-placements.js';

test('every body in a link receives its world placement, including repeated bodies', () => {
  const nodes = [
    { name: 'base', path: '/0', children: [] },
    { name: 'base', path: '/0/0', part: {}, parent: { name: 'base' } },
    { name: 'base_2', path: '/0/1', part: {}, parent: { name: 'base' } },
    { name: 'tip', path: '/0/2/0', part: {}, parent: { name: 'tip' } },
  ];
  let written;
  const model = { traverse: f => nodes.forEach(f), setPlacements: (paths, matrices) => {
    written = { paths, matrices: [...matrices] };
  } };
  const targets = placementTargets(model, [{ name: 'base' }, { name: 'empty' }, { name: 'tip' }]);
  const matrix = x => [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, x, 0, 0, 1];
  place(model, targets, new Float64Array([...matrix(100), ...matrix(200), ...matrix(300)]));
  assert.deepEqual(written.paths, ['/0/0', '/0/1', '/0/2/0']);
  assert.deepEqual(written.matrices, [...matrix(100), ...matrix(100), ...matrix(300)]);
});
