export async function normalizeStl(bytes) {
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

  // Some exporters write adjacent facets with the same directed edge. Orient each
  // manifold patch consistently before golf sees it; do not turn open patches into solids.
  const ids = new Map(), points = [], faces = [], seen = new Set();
  for (let i = 0; i < vertices.length; i += 3) {
    const face = vertices.slice(i, i + 3).map(v => {
      const key = v.join(',');
      if (!ids.has(key)) { ids.set(key, points.length); points.push(v); }
      return ids.get(key);
    });
    const key = [...face].sort((a, b) => a - b).join(',');
    if (new Set(face).size < 3 || seen.has(key)) continue;
    seen.add(key); faces.push(face);
  }
  const edges = new Map(), neighbors = faces.map(() => []);
  faces.forEach((face, index) => face.forEach((a, k) => {
    const b = face[(k + 1) % 3], key = `${Math.min(a,b)},${Math.max(a,b)}`;
    if (!edges.has(key)) edges.set(key, []);
    edges.get(key).push({ index, forward: a < b });
  }));
  for (const edge of edges.values()) {
    if (edge.length !== 2) continue;
    const [a,b] = edge, flip = a.forward === b.forward;
    neighbors[a.index].push([b.index, flip]); neighbors[b.index].push([a.index, flip]);
  }
  const flips = new Map();
  for (let seed = 0; seed < faces.length; seed++) {
    if (flips.has(seed)) continue;
    const queue = [seed]; flips.set(seed, false);
    for (let i = 0; i < queue.length; i++) {
      for (const [other, flip] of neighbors[queue[i]]) {
        if (flips.has(other)) continue;
        flips.set(other, flips.get(queue[i]) !== flip); queue.push(other);
      }
    }
    // Keep the patch's dominant source orientation.
    const invert = queue.filter(i => flips.get(i)).length > queue.length / 2;
    for (const i of queue) if (flips.get(i) !== invert) faces[i].reverse();
  }
  const output = new Uint8Array(84 + faces.length * 50);
  const out = new DataView(output.buffer);
  out.setUint32(80, faces.length, true);
  faces.forEach((face, t) => face.forEach((index, corner) => {
    for (let k = 0; k < 3; k++) out.setFloat32(
      84 + t * 50 + 12 + corner * 12 + k * 4, points[index][k], true);
  }));
  return { bytes: output, sourceTriangles, method: "full" };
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
