import assert from 'node:assert/strict';
import { convertStl } from '../mesh-conversion.js';

// A binary STL containing one triangle whose three vertices coincide.
const degenerate = new Uint8Array(134);
new DataView(degenerate.buffer).setUint32(80, 1, true);
for (const full of [false, true]) {
  await assert.rejects(convertStl(degenerate, full, () => {
    assert.fail('Degenerate triangles must not reach the kernel');
  }), { message: 'Empty STL conversion' });
}
// A kernel that tessellates a valid sheet to nothing must also fail.
const valid = degenerate.slice();
const view = new DataView(valid.buffer);
view.setFloat32(108, 1, true);
view.setFloat32(124, 1, true);
let freed = 0;
await assert.rejects(convertStl(valid, true, () => ({
  mesh: () => ({ points: () => [], triangles: () => [], free: () => freed++ }),
  free: () => freed++,
})), { message: 'Empty STL conversion' });
assert.equal(freed, 2);
