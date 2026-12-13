import { simplifyStl, stlSheets, DISPLAY_TRIANGLE_BUDGET } from './mesh-quality.js';

export async function convertStl(bytes, full, import_stl) {
  const reduced = await simplifyStl(bytes, full ? Infinity : DISPLAY_TRIANGLE_BUDGET);
  // STL has no units. URDF source coordinates are metres before its mesh scale.
  const view = new DataView(reduced.bytes.buffer);
  for (let at = 84; at < reduced.bytes.length; at += 50) {
    for (let k = 0; k < 9; k++) {
      const coordinate = at + 12 + k * 4;
      view.setFloat32(coordinate, view.getFloat32(coordinate, true) * 1000, true);
    }
  }
  const points = [], triangles = [];
  const sheets = stlSheets(reduced.bytes);
  for (const sheet of sheets) {
    let part, mesh;
    try {
      part = import_stl(sheet);
      mesh = part.mesh(0.12, 15);
      const offset = points.length / 3;
      for (const index of mesh.triangles()) triangles.push(index + offset);
      for (const point of mesh.points()) points.push(point / 1000);
    } finally { mesh?.free(); part?.free(); }
  }
  if (!points.length || !triangles.length) throw new Error('Empty STL conversion');
  const positions = new Float32Array(points), indices = new Uint32Array(triangles);
  return { positions, indices, reduced, sheets };
}
