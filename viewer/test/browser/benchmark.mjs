// Runtime upstream loads and software-rendering measurements. Run from the repository root.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { resolve } from 'node:path';
const label = process.env.FORE_SHOT_LABEL ?? 'after';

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
  const deadline = Date.now() + 300000;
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
  await call('Page.navigate', { url: `http://localhost:${port}/?replay=recordings/demo.jsonl.gz` });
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
  for (const mode of (process.env.FORE_CAPTURE_ONLY ? [] : ['meshes', 'overlay', 'collision', 'capsules'])) {
    await evaluate(`document.querySelector('#geometry-mode').value='${mode}';document.querySelector('#geometry-mode').dispatchEvent(new Event('change'))`);
    // Exclude shader compilation and mode-switch queues from steady rendering samples.
    await evaluate(`new Promise(resolve=>requestAnimationFrame(()=>
      requestAnimationFrame(()=>requestAnimationFrame(()=>resolve(true)))))`);
    fps[mode] = await evaluate(`new Promise(resolve=>{let frames=0;const start=performance.now();
      function tick(){frames++;if(performance.now()-start>=5000)resolve(frames*1000/(performance.now()-start));else requestAnimationFrame(tick)}requestAnimationFrame(tick)})`);
    const shot = await call('Page.captureScreenshot', { format: 'png' });
    await writeFile(`${shots}/${label}-${mode}.png`, Buffer.from(shot.data, 'base64'));
  }
  let movingFps;
  if (!process.env.FORE_CAPTURE_ONLY) {
    await evaluate(`document.querySelector('#geometry-mode').value='meshes';
      document.querySelector('#geometry-mode').dispatchEvent(new Event('change'));
      document.querySelector('#replay-play').click()`);
    movingFps = await evaluate(`new Promise(resolve=>{let frames=0;const start=performance.now();
      function tick(){frames++;if(performance.now()-start>=5000)resolve(frames*1000/(performance.now()-start));else requestAnimationFrame(tick)}requestAnimationFrame(tick)})`);
    await evaluate(`document.querySelector('#replay-play').click();
      document.querySelector('#replay-time').value=30;document.querySelector('#replay-time').dispatchEvent(new Event('input'))`);
  }
  await evaluate(`document.querySelectorAll('#robot-list button')[0].click();
    document.querySelector('#geometry-mode').value='meshes';
    document.querySelector('#geometry-mode').dispatchEvent(new Event('change'))`);
  const layouts = [];
  for (const [width,height] of [[1600,1000],[1280,800],[390,844]]) {
    await call('Emulation.setDeviceMetricsOverride', {width,height,deviceScaleFactor:1,mobile:false});
    await evaluate(`document.querySelector('#reset-view').click()`);
    await evaluate(`new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r)))`);
    const boxes = await evaluate(`(()=>{
      const ids=['title','robots','right','scene','caption','controls','replay-controls','assembly'];
      return ids.map(id=>{const e=document.getElementById(id),r=e.getBoundingClientRect();
        return {id,x:r.x,y:r.y,right:r.right,bottom:r.bottom,hidden:e.hidden};});})()`);
    for (let i=0;i<boxes.length;i++) for(let j=i+1;j<boxes.length;j++) {
      const a=boxes[i],b=boxes[j];
      if (a.hidden || b.hidden) continue;
      if (label !== 'before') assert.ok(Math.min(a.right,b.right)<=Math.max(a.x,b.x) ||
        Math.min(a.bottom,b.bottom)<=Math.max(a.y,b.y), `${width}: ${a.id} overlaps ${b.id}`);
    }
    layouts.push({width,height,boxes});
    const shot = await call('Page.captureScreenshot', {format:'png'});
    await writeFile(`${shots}/${label}-${width}x${height}.png`, Buffer.from(shot.data,'base64'));
    if (width===390) {
      await evaluate(`document.querySelector('#controls').scrollIntoView()`);
      await evaluate(`new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r)))`);
      const lower = await call('Page.captureScreenshot', {format:'png'});
      await writeFile(`${shots}/${label}-390x844-controls.png`,Buffer.from(lower.data,'base64'));
      await evaluate('window.scrollTo(0,0)');
    }
  }
  const layout = await evaluate(`(()=>{
    const ids=['title','robots','right','scene','caption','controls','replay-controls','assembly'];
    return Object.fromEntries(ids.map(id=>{const r=document.getElementById(id).getBoundingClientRect();
      return [id,{x:r.x,y:r.y,width:r.width,height:r.height}]}));})()`);
  await call('Emulation.setDeviceMetricsOverride', {width:1600,height:1000,deviceScaleFactor:1,mobile:false});
  await evaluate(`document.querySelector('#replay-time').value=0.1;
    document.querySelector('#replay-time').dispatchEvent(new Event('input'));
    document.querySelector('#reset-view').click()`);
  await evaluate(`new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r)))`);
  const initial = await call('Page.captureScreenshot', {format:'png'});
  await writeFile(`${shots}/${label}-initial.png`,Buffer.from(initial.data,'base64'));
  const builtins = await evaluate(`({
    visibleButtons:[...document.querySelectorAll('#scene button')].filter(e=>e.getClientRects().length).length,
    assembly:app.stage.cinema.assemblyTree, cube:app.stage.cinema.viewCube,
    measure:app.stage.cinema.measure, ruler:app.stage.cinema.ruler,
    gizmo:app.stage.cinema.motionGizmo})`);
  assert.equal(builtins.assembly, true, 'assembly tree is available');
  const metrics = await evaluate(`(async()=> (await import('./robot-model.js')).meshMetrics)()`);
  const renderer = await evaluate(`(()=>{const gl=app.stage.renderer.getContext();return gl.getParameter(gl.getExtension('WEBGL_debug_renderer_info').UNMASKED_RENDERER_WEBGL)})()`);
  console.log(JSON.stringify({ viewport: [1600,1000], renderer, fps, movingFps, builtins, layouts, layout, transfers: [...transfers.values()], ...metrics }, null, 2));
} finally {
  ws?.close();
  for (const child of [chrome, server]) { child.kill('SIGTERM'); await new Promise(r => child.exitCode === null && child.signalCode === null ? child.once('exit', r) : r()); }
  await rm(profile, { recursive: true, force: true });
}
