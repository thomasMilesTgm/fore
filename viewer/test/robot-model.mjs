import assert from 'node:assert/strict';
import { test } from 'node:test';
import { DOMParser } from 'linkedom';
import { meshReferences } from '../robot-model.js';
globalThis.DOMParser = DOMParser;
test('fetches the union of visual and collision references, keeping exact import names', () => {
  const xml = `<robot><link><visual><geometry><mesh filename="../meshes/a.stl"/></geometry></visual>
    <collision><geometry><mesh filename="../meshes/a.stl"/></geometry></collision>
    <collision><geometry><mesh filename="../meshes/b.stl"/></geometry></collision></link></robot>`;
  assert.deepEqual(meshReferences(xml, 'https://example.test/urdf/model.urdf'), [
    { name: '../meshes/a.stl', url: 'https://example.test/meshes/a.stl' },
    { name: '../meshes/b.stl', url: 'https://example.test/meshes/b.stl' },
  ]);
});
