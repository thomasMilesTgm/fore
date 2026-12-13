// Display-only topology-preserving edge collapse. The bridge's golf enclosures remain untouched.
import { MeshoptSimplifier } from "./vendor/meshoptimizer/meshopt_simplifier.module.js";

export const DISPLAY_TRIANGLE_BUDGET = 1500;
const SIMPLIFICATION_RELATIVE_ERROR = 0.005;
const CLUSTER_INITIAL_DIVISIONS = 64;
const CLUSTER_COARSENING_RATIO = 0.75;

export async function simplifyStl(bytes, budget = DISPLAY_TRIANGLE_BUDGET) {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const count = bytes.length >= 84 ? view.getUint32(80, true) : 0;
  const binary = 84 + count * 50 === bytes.length;
  const vertices = binary ? Array.from({ length: count * 3 }, (_, i) =>
    Array.from({ length: 3 }, (_, k) => view.getFloat32(84 + Math.floor(i / 3) * 50 + 12 + (i % 3) * 12 + k * 4, true))) :
    [...new TextDecoder().decode(bytes).matchAll(/vertex\s+([^\s]+)\s+([^\s]+)\s+([^\s]+)/gi)]
      .map(m => m.slice(1).map(Number));
  if (!vertices.length || vertices.length % 3 || vertices.some(v => !v.every(Number.isFinite))) {
    throw new Error('Invalid STL vertices');
  }
  const sourceTriangles = vertices.length / 3;

  await MeshoptSimplifier.ready;
  const unique = new Map(), points = [];
  const indices = new Uint32Array(vertices.map(v => {
    const key = v.join(',');
    if (!unique.has(key)) { unique.set(key, points.length / 3); points.push(...v); }
    return unique.get(key);
  }));
  // Stop at 0.5% of each mesh's extent, even if topology prevents reaching the budget.
  let [reduced, error] = MeshoptSimplifier.simplify(indices, new Float32Array(points), 3,
    Math.min(sourceTriangles, budget) * 3, SIMPLIFICATION_RELATIVE_ERROR, ['LockBorder']);
  let method = reduced.length === indices.length ? "full" : "edge collapse";
  if (reduced.length > budget * 3) {
    method = "vertex clustering";
    // Imported visual meshes with coincident seams can prevent edge collapse. Cluster those
    // vertices, then split non-manifold edges into golf sheets. Never use this for claims.
    const min = [Infinity, Infinity, Infinity], max = [-Infinity, -Infinity, -Infinity];
    for (const v of vertices) v.forEach((x, k) => {
      min[k] = Math.min(min[k], x); max[k] = Math.max(max[k], x);
    });
    const extent = Math.max(...max.map((x, k) => x - min[k]));
    for (let divisions = CLUSTER_INITIAL_DIVISIONS; ; divisions = Math.max(1, Math.floor(divisions * CLUSTER_COARSENING_RATIO))) {
      const cells = new Map();
      const remap = Array.from({ length: points.length / 3 }, (_, i) => {
        const v = points.slice(i * 3, i * 3 + 3);
        const key = v.map((x, k) => Math.round((x - min[k]) / extent * divisions)).join(',');
        if (!cells.has(key)) cells.set(key, i);
        return cells.get(key);
      });
      const faces = [], seen = new Set();
      for (let i = 0; i < indices.length; i += 3) {
        const face = Array.from(indices.slice(i, i + 3), v => remap[v]);
        const key = [...face].sort((a,b) => a-b).join(',');
        if (new Set(face).size < 3 || seen.has(key)) continue;
        seen.add(key); faces.push(...face);
      }
      reduced = new Uint32Array(faces);
      if (faces.length <= budget * 3 || divisions === 1) break;
    }
  }
  const output = new Uint8Array(84 + reduced.length / 3 * 50);
  const out = new DataView(output.buffer);
  out.setUint32(80, reduced.length / 3, true);
  reduced.forEach((index, i) => {
    for (let k = 0; k < 3; k++) out.setFloat32(
      84 + Math.floor(i / 3) * 50 + 12 + (i % 3) * 12 + k * 4, points[index * 3 + k], true);
  });
  return { bytes: output, sourceTriangles, error, method };
}

// Upstream visual STLs contain duplicate directed edges and disjoint inward shells.
// Separate edge conflicts into sheets, retaining every triangle. Each connected shell is
// imported separately so golf does not interpret disjoint visual pieces as ambiguous voids.
export function stlSheets(bytes) {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const count = view.getUint32(80, true), ids = new Map(), triangles = [];
  for (let t = 0; t < count; t++) {
    const face = [];
    for (let k = 0; k < 3; k++) {
      const key = [0, 1, 2].map(i => view.getFloat32(84 + t * 50 + 12 + k * 12 + i * 4, true)).join(',');
      if (!ids.has(key)) ids.set(key, ids.size);
      face.push(ids.get(key));
    }
    if (new Set(face).size === 3) triangles.push({ t, face });
  }
  const batches = [];
  for (const triangle of triangles) {
    const edges = triangle.face.map((v, i, f) => `${v},${f[(i + 1) % 3]}`);
    let batch = batches.find(b => edges.every(e => !b.edges.has(e)));
    if (!batch) { batch = { edges: new Set(), triangles: [] }; batches.push(batch); }
    edges.forEach(e => batch.edges.add(e)); batch.triangles.push(triangle);
  }
  const sheets = [];
  for (const batch of batches) {
    const parent = batch.triangles.map((_, i) => i), owners = new Map();
    const root = i => { while (parent[i] !== i) { parent[i] = parent[parent[i]]; i = parent[i]; } return i; };
    batch.triangles.forEach(({ face }, i) => face.forEach((v, k) => {
      const w = face[(k + 1) % 3], key = [Math.min(v, w), Math.max(v, w)].join(',');
      if (owners.has(key)) parent[root(i)] = root(owners.get(key)); else owners.set(key, i);
    }));
    const components = new Map();
    batch.triangles.forEach(({ t }, i) => {
      const key = root(i); if (!components.has(key)) components.set(key, []);
      components.get(key).push(t);
    });
    for (const list of components.values()) {
      const output = new Uint8Array(84 + list.length * 50);
      new DataView(output.buffer).setUint32(80, list.length, true);
      list.forEach((t, i) => output.set(bytes.subarray(84 + t * 50, 84 + (t + 1) * 50), 84 + i * 50));
      sheets.push(output);
    }
  }
  return sheets;
}
