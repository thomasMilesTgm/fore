import assert from 'node:assert/strict';
import { test } from 'node:test';
import * as THREE from 'three';
import { Capsules } from '../cones.js';

test('capsules interpolate positions while retaining the larger frame radius', () => {
  const capsules = new Capsules(new THREE.Group(), 1);
  const color = new THREE.Color();
  for (const [before, after] of [[0.25, 0.5], [0.5, 0.25], [0.5, 0.5]]) {
    for (const t of [0, 0.25, 0.5, 0.75, 1]) {
      capsules.begin();
      capsules.add(
        { a: [0, 0, 0], b: [0, 2, 0], radius: before },
        { a: [4, 0, 0], b: [4, 2, 0], radius: after },
        t, color, 1);
      capsules.end();
      assert.equal(capsules.balls.used, 2);
      assert.equal(capsules.tubes.used, 1);
      for (const part of capsules.parts) {
        for (let i = 0; i < part.used; i++) {
          const matrix = part.matrices.array.slice(i * 16, (i + 1) * 16);
          assert.equal(matrix[0], 0.5);
          assert.equal(matrix[10], 0.5);
          assert.equal(matrix[12], 4 * t);
        }
      }
    }
  }
});
