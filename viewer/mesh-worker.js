// Golf owns STL import and tessellation, off the animation thread.
import init, { import_stl } from './vendor/golf-js/golf_js.js';
import { convertStl } from './mesh-conversion.js';
import { download } from './download.js';
const ready = (async () => {
  let bytes = await download(new URL('./vendor/golf-js/golf_js_bg.wasm.gz', import.meta.url),
    (_chunk, received) => self.postMessage({ progress: { wasm: received } }));
  // A host may already have applied Content-Encoding: gzip.
  if (bytes[0] === 0x1f && bytes[1] === 0x8b) {
    bytes = await new Response(new Blob([bytes]).stream()
      .pipeThrough(new DecompressionStream('gzip'))).arrayBuffer();
  }
  await init({ module_or_path: bytes });
})();
// Report startup failures even if no mesh has reached the worker yet.
ready.catch(error => self.postMessage({ startupError: `WASM unavailable: ${error.message}` }));
self.onmessage = async ({ data: { id, bytes, full } }) => {
  try {
    await ready.catch(error => { throw new Error(`WASM unavailable: ${error.message}`); });
    const start = performance.now();
    const { positions, indices, reduced, sheets } = await convertStl(bytes, full, import_stl);
    self.postMessage({ id, positions, indices, sourceTriangles: reduced.sourceTriangles,
      method: reduced.method, sheets: sheets.length, triangles: indices.length / 3, ms: performance.now() - start },
      [positions.buffer, indices.buffer]);
  } catch (error) { self.postMessage({ id, error: error.message ?? String(error) }); }
};
