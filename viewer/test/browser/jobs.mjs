// Jobs CAD and capsule fallback regression. Requires local models, fore-bridge and Chrome.
// Run from the repository root: node viewer/test/browser/jobs.mjs
// Set FORE_EXPECT_MESHES=1 to also require a working optional golf_js WASM build.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { mkdtemp, mkdir, writeFile } from 'node:fs/promises';
import { resolve } from 'node:path';

const port = Number(process.env.FORE_TEST_PORT ?? 18581), debug = port + 1;
const sleep = ms => new Promise(r => setTimeout(r, ms));
await mkdir('target', { recursive: true });
const profile = await mkdtemp(resolve('target/fore-browser-test-'));
const server = spawn('python3', ['-m', 'http.server', String(port), '--bind', '127.0.0.1', '--directory', resolve('viewer')],
  { stdio: 'ignore' });
const chrome = spawn('/opt/google/chrome/chrome', ['--headless=new', '--no-sandbox', '--use-angle=swiftshader',
  '--enable-unsafe-swiftshader', `--remote-debugging-port=${debug}`,
  `--user-data-dir=${profile}`, 'about:blank'], { stdio: 'ignore' });
let ws, bridge, blockKernel = false;
try {
  for (let i = 0; i < 100; i++) {
    try { await fetch(`http://127.0.0.1:${debug}/json/version`); break; }
    catch { await sleep(100); }
  }
  const tab = await (await fetch(`http://127.0.0.1:${debug}/json/new?about:blank`,
    { method: 'PUT' })).json();
  ws = new WebSocket(tab.webSocketDebuggerUrl);
  await new Promise(r => { ws.onopen = r; });
  let sequence = 0;
  const pending = new Map(), errors = [], requests = [];
  ws.onmessage = event => {
    const message = JSON.parse(event.data);
    if (message.id) { pending.get(message.id)?.(message); pending.delete(message.id); }
    if (message.method === 'Target.attachedToTarget') {
      const sessionId = message.params.sessionId;
      void (async () => {
        await call('Network.enable', {}, sessionId);
        if (blockKernel) await call('Network.setBlockedURLs', { urls: ['*.wasm.gz'] }, sessionId);
        await call('Runtime.runIfWaitingForDebugger', {}, sessionId);
      })();
    }
    if (message.method === 'Fetch.requestPaused') {
      const bytes = Buffer.from('not an STL');
      void call('Fetch.fulfillRequest', { requestId: message.params.requestId,
        responseCode: 200, body: bytes.toString('base64') });
    }
    if (message.method === 'Runtime.exceptionThrown') errors.push(message.params);
    if (message.method === 'Network.requestWillBeSent') requests.push(message.params.request.url);
  };
  const call = (method, params = {}, sessionId) => new Promise((resolve, reject) => {
    const id = ++sequence;
    const timer = setTimeout(() => reject(Error(`${method} timed out`)), 120000);
    pending.set(id, message => {
      clearTimeout(timer);
      message.error ? reject(message.error) : resolve(message.result);
    });
    ws.send(JSON.stringify({ id, method, params, sessionId }));
  });
  const evaluate = async expression => {
    const result = await call('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true, replMode: true });
    if (result.exceptionDetails) throw Error(result.exceptionDetails.exception?.description);
    return result.result.value;
  };
  const waitFor = async (expression, label, timeout = 60000) => {
    const deadline = Date.now() + timeout;
    while (Date.now() < deadline) {
      if (await evaluate(expression)) return;
      await sleep(100);
    }
    throw Error(`Timed out waiting for ${label}`);
  };
  const ready = `document.documentElement.dataset.meshes === "ready" &&
    document.documentElement.dataset.drawn === "true" &&
    document.documentElement.dataset.state === "live"`;
  await call('Runtime.enable'); await call('Page.enable'); await call('Network.enable');
  await call('Target.setAutoAttach', { autoAttach: true, waitForDebuggerOnStart: true, flatten: true });
  await call('Network.setBlockedURLs', { urls: ['https://*'] });
  await call('Emulation.setDeviceMetricsOverride',
    { width: 1600, height: 1000, deviceScaleFactor: 1, mobile: false });
  await call('Page.addScriptToEvaluateOnNewDocument',
    { source: "localStorage.setItem('fore-viewer-intro-v1', 'seen')" });
  bridge = spawn('target/debug/fore-bridge', ['--simulate','--layout','jobs','--port',String(port+2),'--quiet'], {stdio:'ignore'});

  await call('Page.navigate', { url: `http://127.0.0.1:${port}/?live&geometry=meshes&ws=ws://127.0.0.1:${port+2}` });
  const shots = resolve(process.env.FORE_SCREENSHOT_DIR ?? 'target/meshes-shots');
  await mkdir(shots, { recursive: true });
  const screenshot = async name => {
    const result = await call('Page.captureScreenshot', { format: 'png' });
    await writeFile(`${shots}/${name}.png`, Buffer.from(result.data, 'base64'));
  };

  for (let i=0; i<500; i++) {
    assert.notEqual(await evaluate('document.documentElement.dataset.state'), 'failed', JSON.stringify(errors));
    if (await evaluate('document.documentElement.dataset.meshes === "ready" && document.documentElement.dataset.drawn === "true"')) break;
    await sleep(100);
  }
  await evaluate('window.app = await import("./main.js"); undefined');
  assert.equal(await evaluate('document.documentElement.dataset.state'), 'live');
  assert.equal(await evaluate('app.robots.list.length'), 5);
  const verifyEnvironment = async () => {
    const fixtures = await evaluate(`app.stage.world.children.filter(c => c.isGroup && c.children.length === 6)
      .map(c => c.children.map(m => {m.geometry.computeBoundingBox(); return {name:m.name,
        min:m.geometry.boundingBox.min.toArray(), max:m.geometry.boundingBox.max.toArray(),
        triangles:m.geometry.index.count / 3};}))`);
    assert.equal(fixtures.length, 1); assert.equal(fixtures[0].length, 6);
    assert.ok(Math.abs(fixtures[0][0].max[2] - 1.1) < 1e-6);
    assert.equal(fixtures[0][2].max[2], 0.75);
    assert.ok(fixtures[0][0].triangles > 12, 'golf gripper recess is tessellated');
    assert.ok(await evaluate(`app.stage.world.children.some(c => c.isGroup && c.visible &&
      c.children.some(m => m.name === 'parcel' && m.geometry.index.count === 36))`));
  };
  await verifyEnvironment();
  const expectMeshes = process.env.FORE_EXPECT_MESHES === '1';
  assert.ok(await evaluate(`app.robots.list.every(r => r.capsuleOnly === ${!expectMeshes})`), 'expected geometry mode');
  await screenshot('jobs-golf-environment');
  await waitFor(`app.stage.world.children.some(c => c.isGroup && c.visible &&
    c.children.some(m => m.name === 'parcel') && c.position.z > 1.25)`, 'raised carried parcel');
  await screenshot('jobs-carry');
  // The same golf environment remains visible when robot WASM cannot load.
  blockKernel = true;
  await call('Network.setCacheDisabled', {cacheDisabled:true});
  await call('Network.setBlockedURLs', {urls:['https://*', '*.wasm.gz', '*.wasm']});
  await call('Page.reload', {ignoreCache:true});
  await waitFor(ready, "fallback scene drawn");
  await evaluate('window.app = await import("./main.js"); undefined');
  await verifyEnvironment();
  assert.ok(await evaluate('app.robots.list.every(r => r.capsuleOnly)'), 'capsule fallback active');
  await screenshot('jobs-fallback');
  for (const [layout, count] of [['five', 5]]) {
    bridge.kill();
    await new Promise(r => bridge.exitCode !== null || bridge.signalCode !== null ? r() : bridge.once('exit', r));
    bridge = spawn('target/debug/fore-bridge', ['--simulate', '--layout', layout, '--port', String(port + 2), '--quiet'], {stdio:'ignore'});
    await sleep(3000);
    await call('Page.reload', {ignoreCache:true});
    await evaluate('window.app = await import("./main.js"); undefined');
    for (let i = 0; i < 300; i++) {
      if (await evaluate(`app.robots.list.length === ${count} && document.documentElement.dataset.state === "live"`)) break;
      await sleep(100);
    }
    assert.equal(await evaluate('app.robots.list.length'), count);
    assert.equal(await evaluate('app.stage.world.children.some(c => c.children?.some(m => m.name === "platform" || m.name === "parcel"))'), false);
    assert.equal(await evaluate('document.documentElement.dataset.state'), 'live');
    await screenshot(`${layout}-unchanged`);
  }
  assert.equal(errors.length,0,JSON.stringify(errors));
  console.log('PASS: five layout regression; six golf environment meshes with gripper recesses; visible parcel; capsule fallback retains identical environment; no browser exceptions. Robot meshes expected:', expectMeshes);

} finally {
  ws?.close(); bridge?.kill(); chrome.kill(); server.kill();
}
