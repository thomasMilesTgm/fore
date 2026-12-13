// Runtime upstream loads and software-rendering measurements. Run from the repository root.
import { spawn } from 'node:child_process';
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { resolve } from 'node:path';
const full = process.argv.includes('--full');
const port = Number(process.env.FORE_BENCH_PORT ?? 18561), debug = port + 1;
const shots = resolve(process.env.FORE_SCREENSHOT_DIR ?? 'target/meshes-shots');
await mkdir(shots, { recursive: true });
const profile = await mkdtemp(resolve('target/mesh-benchmark-'));
const server = spawn('python3', ['scripts/viewer-server.py', String(port), resolve(process.env.FORE_BENCH_VIEWER_ROOT ?? 'viewer'), ''], { stdio: 'ignore' });
const chrome = spawn('/opt/google/chrome/chrome', ['--headless=new', '--no-sandbox',
  '--use-angle=swiftshader', '--enable-unsafe-swiftshader', `--remote-debugging-port=${debug}`,
  `--user-data-dir=${profile}`, 'about:blank'], { stdio: 'ignore' });
const poll = () => new Promise(r => setTimeout(r, 100));
let ws;
try {
  const deadline = Date.now() + 120000;
  let tabs;
  while (!tabs) {
    try { tabs = await (await fetch(`http://localhost:${debug}/json`)).json(); }
    catch { if (Date.now() > deadline) throw Error('Chrome startup timeout'); await poll(); }
  }
  ws = new WebSocket(tabs.find(tab => tab.type === 'page').webSocketDebuggerUrl); await new Promise(r => ws.onopen = r);
  let id = 0; const jobs = new Map(), transfers = new Map();
  ws.onmessage = e => {
    const m = JSON.parse(e.data);
    if (m.id) { jobs.get(m.id)(m); jobs.delete(m.id); }
    const key = `${m.sessionId ?? ''}:${m.params?.requestId}`;
    if (m.method === 'Network.responseReceived') transfers.set(key, {
      url: m.params.response.url, status: m.params.response.status, bytes: 0, decoded: 0,
      encoding: m.params.response.headers['content-encoding'] ?? 'identity',
    });
    if (m.method === 'Network.dataReceived' && transfers.has(key))
      transfers.get(key).decoded += m.params.dataLength;
    if (m.method === 'Network.loadingFinished' && transfers.has(key))
      transfers.get(key).bytes = m.params.encodedDataLength;
    if (m.method === 'Target.attachedToTarget') {
      const session = m.params.sessionId;
      void (async () => {
        await call('Network.enable', {}, session);
        await call('Network.setCacheDisabled', { cacheDisabled: true }, session);
        await call('Runtime.runIfWaitingForDebugger', {}, session);
      })();
    }
  };
  const call = (method, params = {}, sessionId) => new Promise((resolve, reject) => {
    const next = ++id;
    const timer = setTimeout(() => reject(Error(`${method} timed out`)), 60000);
    jobs.set(next, m => { clearTimeout(timer); m.error ? reject(m.error) : resolve(m.result); });
    ws.send(JSON.stringify({ id: next, method, params, sessionId }));
  });
  const evaluate = async expression => {
    const result = await call('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
    if (result.exceptionDetails) throw Error(JSON.stringify(result.exceptionDetails));
    return result.result.value;
  };
  await call('Network.enable');
  await call('Target.setAutoAttach', { autoAttach: true, waitForDebuggerOnStart: true, flatten: true });
  await call('Network.setCacheDisabled', { cacheDisabled: true });
  await call('Network.setBlockedURLs', { urls: ['*models/*', '*fonts.googleapis.com*', '*fonts.gstatic.com*'] });
  await call('Emulation.setDeviceMetricsOverride', { width: 1600, height: 1000, deviceScaleFactor: 1, mobile: false });
  await call('Page.addScriptToEvaluateOnNewDocument', { source: "localStorage.setItem('fore-viewer-intro-v1','seen')" });
  await call('Page.navigate', { url: `http://localhost:${port}/?replay=recordings/demo.jsonl.gz${full ? '&fullMeshes' : ''}` });
  while (!await evaluate('document.documentElement.dataset.meshes === "ready"')) {
    if (Date.now() > deadline) throw Error('Mesh loading timeout'); await poll();
  }
  await evaluate("(async()=>{window.app = await import('./main.js'); return true})()");
  if (!await evaluate('app.robots.list.every(r=>!r.capsuleOnly)')) throw Error('A model fell back');
  await evaluate(`document.querySelector('#intro').close();
    if(document.querySelector('#replay-play').textContent==='Pause')document.querySelector('#replay-play').click();
    document.querySelector('#replay-time').value=30;document.querySelector('#replay-time').dispatchEvent(new Event('input'));
    document.querySelectorAll('#robot-list button')[1].click()`);
  const fps = {};
  for (const mode of ['meshes', 'overlay', 'capsules']) {
    await evaluate(`document.querySelector('#geometry-mode').value='${mode}';document.querySelector('#geometry-mode').dispatchEvent(new Event('change'))`);
    fps[mode] = await evaluate(`new Promise(resolve=>{let frames=0;const start=performance.now();
      function tick(){frames++;if(performance.now()-start>=5000)resolve(frames*1000/(performance.now()-start));else requestAnimationFrame(tick)}requestAnimationFrame(tick)})`);
    const shot = await call('Page.captureScreenshot', { format: 'png' });
    await writeFile(`${shots}/${full ? 'full' : 'final'}-${mode}.png`, Buffer.from(shot.data, 'base64'));
  }
  const metrics = await evaluate(`(async()=> (await import('./golf-mesh.js')).meshMetrics)()`);
  const renderer = await evaluate(`(()=>{const gl=app.stage.renderer.getContext();return gl.getParameter(gl.getExtension('WEBGL_debug_renderer_info').UNMASKED_RENDERER_WEBGL)})()`);
  console.log(JSON.stringify({ full, viewport: [1600,1000], renderer, fps, transfers: [...transfers.values()], ...metrics }, null, 2));
} finally {
  ws?.close();
  for (const child of [chrome, server]) { child.kill('SIGTERM'); await new Promise(r => child.exitCode === null && child.signalCode === null ? child.once('exit', r) : r()); }
  await rm(profile, { recursive: true, force: true });
}
