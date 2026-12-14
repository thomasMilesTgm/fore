import init, { Robot } from './vendor/golf-js/golf_js.js';
import { download } from './download.js';
import { modelSource } from './model-sources.js';
export const downloadProgress = { wasm: 0, meshes: 0, done: 0, total: 0 };
export const meshMetrics = { bytes: 0, started: performance.now(), models: [] };
const progress = () => window.dispatchEvent(new CustomEvent('mesh-progress'));
let ready;
function kernel() {
  return ready ??= (async () => {
    let bytes = await download(new URL('./vendor/golf-js/golf_js_bg.wasm.gz', import.meta.url),
      (_chunk, received) => { downloadProgress.wasm = received; progress(); });
    if (bytes[0] === 0x1f && bytes[1] === 0x8b) {
      bytes = await new Response(new Blob([bytes]).stream()
        .pipeThrough(new DecompressionStream('gzip'))).arrayBuffer();
    }
    await init({ module_or_path: bytes });
  })().catch(error => { throw Error(`WASM unavailable: ${error.message}`); });
}

export function meshReferences(text, url) {
  const xml = new DOMParser().parseFromString(text, 'text/xml');
  return [...new Set([...xml.querySelectorAll('visual geometry mesh, collision geometry mesh')]
    .map(mesh => mesh.getAttribute('filename')))].map(name => ({ name, url: new URL(name, url).href }));
}

// Parallel downloads per model, few enough to bound memory and connection pressure; results
// keep the URDF's order.
const MESH_DOWNLOADS = 8;

function downloadAll(refs) {
  const bytes = new Array(refs.length);
  let next = 0;
  const worker = async () => {
    while (next < refs.length) {
      const index = next++;
      const ref = refs[index];
      try {
        bytes[index] = await download(ref.url, chunk => {
          downloadProgress.meshes += chunk; meshMetrics.bytes += chunk; progress();
        });
      } catch (error) { throw Error(`${ref.name}: ${error.message}`); }
      downloadProgress.done++; progress();
    }
  };
  const all = Promise.all(Array.from({ length: Math.min(MESH_DOWNLOADS, refs.length) }, worker))
    .then(() => bytes);
  all.catch(() => {});
  return all;
}

export async function loadModels(names, onReady, onFailure) {
  const sources = await Promise.allSettled(names.map(name => modelSource(name)));
  const references = sources.map(source => source.status === 'fulfilled'
    ? meshReferences(source.value.text, source.value.url) : []);
  downloadProgress.total += references.reduce((n, refs) => n + refs.length, 0);
  progress();
  // Start every model's mesh downloads at once; each model then imports as soon as its own are in.
  const meshes = references.map(refs => downloadAll(refs));
  for (const [i, name] of names.entries()) {
    try {
      if (sources[i].status === 'rejected') throw sources[i].reason;
      await kernel();
      const bytes = await meshes[i];
      await new Promise(resolve => requestAnimationFrame(resolve));
      const start = performance.now();
      const robot = Robot.from_urdf(sources[i].value.text, references[i].map(ref => ref.name), bytes);
      const linkHandles = robot.links(), jointHandles = robot.joints();
      const links = linkHandles.map(link => ({ name: link.name(), parent: link.parent() }));
      const joints = jointHandles.map(joint => ({ name: joint.name(), kind: joint.kind() }));
      [...linkHandles, ...jointHandles].forEach(handle => handle.free());
      const template = { robot, links, joints,
        visual: robot.visual_assembly(0.5, 15), collision: robot.collision_assembly(0.5, 15) };
      meshMetrics.models.push({ name, importMs: performance.now() - start,
        visualBytes: template.visual.length, collisionBytes: template.collision.length });
      await onReady(name, template);
    } catch (error) { onFailure(name, error); }
  }
}
