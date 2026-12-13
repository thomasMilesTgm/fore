import assert from 'node:assert/strict';
import { simplifyStl, stlSheets } from '../mesh-quality.js';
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
const result = await simplifyStl(stl, Infinity);
assert.equal(result.sourceTriangles, 2);
const sheets = stlSheets(result.bytes);
assert.equal(sheets.length, 2, 'conflicting half edges become separate sheets');
assert.deepEqual(sheets.map(b => new DataView(b.buffer).getUint32(80,true)), [1, 1]);
await assert.rejects(simplifyStl(new Uint8Array()), /Invalid STL/);
console.log('mesh quality: ASCII normalization, sheet separation and invalid input passed');
