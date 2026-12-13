// Weld tessellation seams, discard coincident triangles and split normals at hard creases.
// Coordinates remain unchanged. The crease is measured between adjacent face normals.
export function shadeMesh(points, triangles, creaseDegrees = 40) {
  const vertices = [], lookup = new Map(), remap = [];
  for (let i = 0; i < points.length; i += 3) {
    const key = `${points[i]},${points[i + 1]},${points[i + 2]}`;
    if (!lookup.has(key)) { lookup.set(key, vertices.length); vertices.push(points.slice(i, i + 3)); }
    remap.push(lookup.get(key));
  }
  const faces = [], adjacent = vertices.map(() => []), seen = new Set();
  for (let i = 0; i < triangles.length; i += 3) {
    const ids = Array.from(triangles.slice(i, i + 3), index => remap[index]);
    const key = [...ids].sort((a, b) => a - b).join(',');
    if (seen.has(key)) continue;
    seen.add(key);
    const [a, b, c] = ids.map(index => vertices[index]);
    const u = b.map((v, k) => v - a[k]), v = c.map((value, k) => value - a[k]);
    const n = [u[1]*v[2]-u[2]*v[1], u[2]*v[0]-u[0]*v[2], u[0]*v[1]-u[1]*v[0]];
    const length = Math.hypot(...n);
    if (!length) continue;
    const face = { ids, normal: n.map(value => value / length) };
    ids.forEach(index => adjacent[index].push(face));
    faces.push(face);
  }
  const positions = [], normals = [], indices = [], corners = vertices.map(() => new Map());
  const threshold = Math.cos(creaseDegrees * Math.PI / 180);
  for (const face of faces) {
    for (const id of face.ids) {
      const normal = [0, 0, 0];
      for (const neighbor of adjacent[id]) {
        if (face.normal.reduce((sum, x, k) => sum + x * neighbor.normal[k], 0) < threshold) continue;
        neighbor.normal.forEach((x, k) => { normal[k] += x; });
      }
      const length = Math.hypot(...normal);
      const unit = normal.map(x => x / length);
      const key = unit.map(x => x.toFixed(6)).join(',');
      if (!corners[id].has(key)) {
        corners[id].set(key, positions.length / 3);
        positions.push(...vertices[id]); normals.push(...unit);
      }
      indices.push(corners[id].get(key));
    }
  }
  return { positions: new Float32Array(positions), normals: new Float32Array(normals),
    indices: new Uint32Array(indices) };
}
