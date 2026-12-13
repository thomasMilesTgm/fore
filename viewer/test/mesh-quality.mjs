import assert from 'node:assert/strict';
import { normalizeStl, stlSheets } from '../mesh-quality.js';
const stl = new TextEncoder().encode(`solid sheet
facet normal 0 0 1
outer loop
vertex 0 0 0
vertex 1 0 0
vertex 0 1 0
endloop
endfacet
facet normal 0 0 1
outer loop
vertex 0 0 0
vertex 1 0 0
vertex 0 0 1
endloop
endfacet
endsolid sheet`);
const result = await normalizeStl(stl);
assert.equal(result.sourceTriangles, 2);
const sheets = stlSheets(result.bytes);
assert.equal(sheets.length, 1, 'adjacent winding is repaired before import');
assert.deepEqual(sheets.map(b => new DataView(b.buffer).getUint32(80,true)), [2]);
await assert.rejects(normalizeStl(new Uint8Array()), /Invalid STL/);
console.log('mesh quality: ASCII normalization, sheet separation and invalid input passed');

const duplicate = new Uint8Array(184);
const data = new DataView(duplicate.buffer);
data.setUint32(80, 2, true);
for (const at of [84,134]) {
  data.setFloat32(at + 24, 1, true);
  data.setFloat32(at + 40, 1, true);
}
const unique = await normalizeStl(duplicate);
assert.equal(unique.sourceTriangles, 2);
assert.equal(new DataView(unique.bytes.buffer).getUint32(80,true), 1,
  'coincident facets are removed before golf import');
