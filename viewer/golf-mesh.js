import * as THREE from 'three';
import { download } from './download.js';
const cache = new Map(), pending = new Map(), expected = new Set();
let worker, workerFailure, sequence = 0;
export const downloadProgress = { wasm: 0, meshes: 0, done: 0, total: 0 };
function progress() {
  window.dispatchEvent(new CustomEvent('mesh-progress', { detail: downloadProgress }));
}
export function expectMeshes(urls) {
  urls.forEach(url => expected.add(url));
  downloadProgress.total = expected.size;
  progress();
}
export const meshMetrics = { bytes: 0, started: performance.now(), meshes: [] };
export function golfMesh(url) {
  if (!cache.has(url)) {
    expectMeshes([url]);
    cache.set(url, load(url).catch(error => {
      const mesh = new URL(url, document.baseURI).pathname.split('/').pop();
      throw new Error(`${mesh}: ${error.message}`, { cause: error });
    }));
  }
  return cache.get(url);
}
async function load(url) {
  if (!worker) {
    worker = new Worker(new URL('./mesh-worker.js', import.meta.url), { type: 'module' });
    worker.onmessage = ({ data }) => {
      if (data.progress) { Object.assign(downloadProgress, data.progress); progress(); return; }
      if (data.startupError) workerFailure = new Error(data.startupError);
      const job = pending.get(data.id); pending.delete(data.id);
      if (!job) return;
      clearTimeout(job.timer);
      if (data.error) job.reject(new Error(data.error)); else job.resolve(data);
    };
    worker.onerror = event => {
      workerFailure = new Error(event.message);
      for (const job of pending.values()) { clearTimeout(job.timer); job.reject(workerFailure); }
      pending.clear();
    };
  }
  const bytes = await download(url, chunk => { downloadProgress.meshes += chunk; progress(); });
  const sourceBytes = bytes.length;
  meshMetrics.bytes += sourceBytes;
  if (workerFailure) throw workerFailure;
  const result = await new Promise((resolve, reject) => {
    const id = ++sequence;
    const timer = setTimeout(() => {
      pending.delete(id); reject(new Error(`Golf conversion timed out: ${url}`));
    }, 120000);
    pending.set(id, { resolve, reject, timer });
    worker.postMessage({ id, bytes },
      [bytes.buffer]);
  });
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute('position', new THREE.BufferAttribute(result.positions, 3));
  geometry.setIndex(new THREE.BufferAttribute(result.indices, 1));
  geometry.setAttribute('normal', new THREE.BufferAttribute(result.normals, 3));
  meshMetrics.firstMs ??= performance.now() - meshMetrics.started;
  meshMetrics.allMs = performance.now() - meshMetrics.started;
  meshMetrics.meshes.push({ url, bytes: sourceBytes, method: result.method, sourceTriangles: result.sourceTriangles,
    triangles: result.triangles, sheets: result.sheets, conversionMs: result.ms });
  downloadProgress.done++; progress();
  return geometry;
}
