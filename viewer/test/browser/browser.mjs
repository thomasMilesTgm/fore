// Real-time Chrome regression tests. Requires local models, built WASM, fore-bridge and /opt/google/chrome/chrome.
// Run from the repository root: node viewer/test/browser/browser.mjs
// Host cones: FORE_RECORD_DIR=target/trajectory-recordings node scripts/test-fore-live.mjs
// then FORE_TEST_GOLF_ONLY=1 FORE_TEST_HOST_RECORDINGS=1 node viewer/test/browser/browser.mjs
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { mkdtemp, rm, mkdir, writeFile, readFile } from 'node:fs/promises';
import { gunzipSync } from 'node:zlib';
import { resolve } from 'node:path';

const port = Number(process.env.FORE_TEST_PORT ?? 18551), debug = port + 1;
const sleep = ms => new Promise(r => setTimeout(r, ms));
await mkdir('target', { recursive: true });
const profile = await mkdtemp(resolve('target/fore-browser-test-'));
const server = spawn('python3', ['-m', 'http.server', String(port), '--bind', '127.0.0.1', '--directory', resolve(process.env.FORE_TEST_HOST_RECORDINGS ? '.' : 'viewer')],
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
  await call('Runtime.enable'); await call('Page.enable'); await call('Network.enable');
  await call('Target.setAutoAttach', { autoAttach: true, waitForDebuggerOnStart: true, flatten: true });
  await call('Network.setBlockedURLs', { urls: ['https://*'] });
  await call('Emulation.setDeviceMetricsOverride',
    { width: 1600, height: 1000, deviceScaleFactor: 1, mobile: false });
  await call('Page.addScriptToEvaluateOnNewDocument',
    { source: "localStorage.setItem('fore-viewer-intro-v1', 'seen')" });
  const shots = resolve(process.env.FORE_SCREENSHOT_DIR ?? 'target/meshes-shots');
  await mkdir(shots, { recursive: true });
  const screenshot = async name => {
    const result = await call('Page.captureScreenshot', { format: 'png' });
    await writeFile(`${shots}/${name}.png`, Buffer.from(result.data, 'base64'));
  };
  if (!process.env.FORE_TEST_GOLF_ONLY) {
    await call('Page.navigate', { url: `http://127.0.0.1:${port}/?replay=recordings/figure8.jsonl.gz` });
    let capsulesBeforeMeshes = false, sawProgress = false;
    const start = Date.now();
    while (!(await evaluate('document.documentElement.dataset.meshes === "ready"'))) {
      sawProgress ||= await evaluate('document.querySelector("#mesh-note").textContent.includes("bytes received")');
      capsulesBeforeMeshes ||= await evaluate('document.documentElement.dataset.drawn === "true"');
      assert.ok(Date.now() - start < 300000, 'models finish loading');
      await sleep(200);
    }
    assert.ok(capsulesBeforeMeshes, 'capsules draw before meshes finish');
    assert.ok(sawProgress, 'download byte counters are visible during loading');
    await evaluate('window.app = await import("./main.js");undefined');
    assert.equal(await evaluate('app.stage.cinema.preloadKernel'), false);
    assert.equal(await evaluate('(await import("./robot-model.js")).downloadProgress.done'), 68, 'all visual and collision mesh files were fetched');
    assert.equal(await evaluate('app.robots.list.every(r => !r.capsuleOnly)'), true, 'local meshes offline');
    assert.equal(await evaluate('document.querySelector("#geometry-mode").value'), 'overlay');
    assert.equal(await evaluate(`app.stage.cinema.tree.rows.length`), 5);
    assert.equal(await evaluate(`app.robots.list.every(r =>
      r.visualTargets.paths.length === (r.model === 'rpo' ? 24 : 34))`), true);
    await evaluate(`window.linkTarget = {model:app.robots.list[0].visual.name,
      path:app.robots.list[0].visualTargets.paths[0]};
      app.stage.cinema.tree.select(linkTarget)`);
    assert.deepEqual(await evaluate('app.stage.cinema.tree.state.selected'), await evaluate('linkTarget'));
  
    assert.equal(await evaluate('(await import("./test/capsule-robot.mjs")).testCapsuleRobot()'), 9);
    assert.equal(await evaluate('await (await import("./test/browser/lifecycle.js")).lifecycle()'), 19);
    const twoFrames = 'await new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))';
    await evaluate(`app.robots.list[0].visual.hidden=true;${twoFrames}`);
    assert.equal(await evaluate('app.robots.list[0].visual.hidden'), true, 'animation preserves tree hides');
    await evaluate('app.robots.list[0].visual.hidden=false');
    for (const mode of ['overlay', 'collision', 'capsules', 'meshes']) {
      await evaluate(`document.querySelector('#geometry-mode').value='${mode}';
        document.querySelector('#geometry-mode').dispatchEvent(new Event('change'));${twoFrames}`);
      assert.equal(await evaluate(`app.robots.list.every(r =>
        r.visual.hidden === ${!['meshes','overlay'].includes(mode)} && r.collision.hidden === ${!['collision','overlay'].includes(mode)} && r.published.visible === ${mode === 'capsules'})`), true);
    }
    await evaluate('app.stage.renderer.domElement.focus();window.savedCamera=app.stage.cinema.camera.toJSON()');
    await call('Input.dispatchKeyEvent', { type: 'keyDown', key: '1', code: 'Digit1' });
    await call('Input.dispatchKeyEvent', { type: 'keyUp', key: '1', code: 'Digit1' });
    await evaluate(twoFrames);
    assert.equal(await evaluate('document.querySelector("#view-title").textContent'), "arm-a1's view");
    assert.deepEqual(await evaluate('app.stage.cinema.camera.toJSON()'), await evaluate('savedCamera'),
      'robot shortcuts do not also change the Cinema camera');
    await call('Input.dispatchKeyEvent', { type: 'keyDown', key: 'v', code: 'KeyV' });
    await call('Input.dispatchKeyEvent', { type: 'keyUp', key: 'v', code: 'KeyV' });
    assert.equal(await evaluate('document.querySelector("#geometry-mode").value'), 'overlay');
    await evaluate(`document.querySelector('#replay-play').click();
      document.querySelector('#replay-time').value=74;
      document.querySelector('#replay-time').dispatchEvent(new Event('input'));${twoFrames}`);
    assert.ok((await evaluate('document.querySelector("#caption").textContent')).includes('Delay'));
    await evaluate(`document.querySelectorAll('#robot-list button')[5].click();
      document.querySelector('#follow').checked=true;
      document.querySelector('#follow').dispatchEvent(new Event('change'));${twoFrames}`);
    assert.notDeepEqual(await evaluate('app.stage.cinema.camera.target.toArray()'),
      await evaluate('savedCamera.target'), 'follow moves the Cinema camera');
    await evaluate(`document.querySelector('#follow').checked=false;
      document.querySelector('#follow').dispatchEvent(new Event('change'));
      document.querySelector('#reset-view').click();${twoFrames}`);
    assert.deepEqual(await evaluate('app.stage.cinema.camera.target.toArray()'), [0, -100, 550]);
    // Fit the recording's outer arms before exercising pointer picking.
    await evaluate(`app.stage.resetView({ position: [0, 4, 8], target: [0, 0.55, 0.1] });${twoFrames}`);
    await evaluate(`window.pickPoint = app.robots.list.find(r => r.name === 'arm-a1').handle
      .getWorldPosition(new (await import('./runtime.js')).THREE.Vector3())
      .project(app.stage.camera).toArray();undefined`);
    const point = await evaluate('pickPoint');
    assert.ok(Math.abs(point[0]) < 1 && Math.abs(point[1]) < 1, `robot picking point is on screen: ${point}`);
    const rect = await evaluate(`(()=>{const r=document.querySelector('#scene').getBoundingClientRect();return {x:r.x,y:r.y,w:r.width,h:r.height}})()`);
    const click = { x: rect.x + (point[0] + 1) * rect.w / 2,
      y: rect.y + (1 - point[1]) * rect.h / 2, button: 'left' };
    await call('Input.dispatchMouseEvent', { ...click, type: 'mousePressed', buttons: 1, clickCount: 1 });
    await call('Input.dispatchMouseEvent', { ...click, type: 'mouseReleased', buttons: 0, clickCount: 1 });
    assert.equal(await evaluate('document.querySelector("#view-title").textContent'), "arm-a1's view");
    await screenshot('selected-overlay');
    assert.equal(await evaluate('app.stage.cinema.assemblyTree'), true);
    assert.equal(await evaluate(`document.querySelector('.golf-assembly-tree').getClientRects().length`), 1);
    await call('Emulation.setDeviceMetricsOverride',
      {width:390,height:844,deviceScaleFactor:1,mobile:false});
    await evaluate(`document.querySelectorAll('#robot-list button')[0].click()`);
    assert.equal(await evaluate(`document.querySelector('#view').getClientRects().length`), 0,
      'phone ground truth hides the selected-robot panel');
    await call('Emulation.setDeviceMetricsOverride',
      {width:1600,height:1000,deviceScaleFactor:1,mobile:false});
    await evaluate(`document.querySelector('#reset-view').click();${twoFrames}`);
  
    const beforeOrbit = await evaluate('app.stage.cinema.camera.toJSON()');
    await call('Input.dispatchMouseEvent',
      { type: 'mousePressed', x: 800, y: 740, button: 'left', buttons: 1 });
    await call('Input.dispatchMouseEvent',
      { type: 'mouseMoved', x: 860, y: 760, button: 'left', buttons: 1 });
    await call('Input.dispatchMouseEvent',
      { type: 'mouseReleased', x: 860, y: 760, button: 'left', buttons: 0 });
    await evaluate(twoFrames);
    assert.notDeepEqual(await evaluate('app.stage.cinema.camera.toJSON()'), beforeOrbit, 'Cinema orbit');
    // One corrupt STL must reject the whole arm model and retain its capsules.
    await call('Fetch.enable', { patterns: [{ urlPattern: '*rebot_arm*colored_base_link_silver_trim.stl' }] });
    const emptyOrigin = await evaluate('performance.timeOrigin');
    await call('Page.reload', { ignoreCache: true });
    const emptyStart = Date.now();
    while (!await evaluate(`performance.timeOrigin !== ${emptyOrigin} && document.documentElement.dataset.meshes === "ready"`)) {
      assert.ok(Date.now() - emptyStart < 300000, 'corrupt STL fallback finishes');
      await sleep(100);
    }
    await evaluate('window.app=await import("./main.js");undefined');
    await evaluate(`document.querySelector('#replay-time').value=74;
      document.querySelector('#replay-time').dispatchEvent(new Event('input'));${twoFrames}`);
    assert.deepEqual(await evaluate('app.robots.list.map(r => r.capsuleOnly)'),
      [true, true, true, true, false]);
    assert.equal(await evaluate('app.robots.list.filter(r => r.capsuleOnly).every(r => r.root.visible)'), true);
    assert.match(await evaluate('document.querySelector("#mesh-note").textContent'), /rebot_arm: .*using published capsules/);
    await screenshot('empty-stl-capsules');
    await call('Fetch.disable');
    // Force both URDF sources to fail: the rendered fallback must still work in every mode.
    await call('Network.setBlockedURLs', { urls: ['https://*', '*models/*'] });
    await call('Page.reload', { ignoreCache: true });
    await sleep(1000);
    const fallbackStart = Date.now();
    while (!(await evaluate('document.documentElement.dataset.meshes === "ready"'))) {
      assert.ok(Date.now() - fallbackStart < 300000, 'fallback finishes');
      await sleep(200);
    }
    await evaluate('window.app=await import("./main.js");undefined');
    await evaluate(`document.querySelector('#replay-time').value=74;
      document.querySelector('#replay-time').dispatchEvent(new Event('input'));${twoFrames}`);
    for (const mode of ['meshes', 'overlay', 'capsules']) {
      await evaluate(`document.querySelector('#geometry-mode').value='${mode}';
        document.querySelector('#geometry-mode').dispatchEvent(new Event('change'));${twoFrames}`);
      assert.equal(await evaluate('app.robots.list.every(r => r.capsuleOnly && r.root.visible)'), true);
    }
    await screenshot('fetch-failed-capsules');
    assert.equal(await evaluate('document.querySelector("#mesh-note").hidden'), false);
    assert.deepEqual(errors, []);
    // A missing generated kernel must leave a working capsule view too.
    blockKernel = true;
    const previousOrigin = await evaluate('performance.timeOrigin');
    await call('Network.setBlockedURLs', { urls: ['https://*', '*.wasm.gz'] });
    await call('Page.reload', { ignoreCache: true });
    const kernelFailureStart = Date.now();
    while (!await evaluate(`performance.timeOrigin !== ${previousOrigin} && document.documentElement.dataset.meshes === "ready"`)) {
      assert.ok(Date.now() - kernelFailureStart < 300000, 'kernel failure finishes');
      await sleep(100);
    }
    await evaluate('window.app=await import("./main.js");undefined');
    assert.equal(await evaluate('app.robots.list.every(r => r.capsuleOnly)'), true);
    assert.equal(await evaluate('document.querySelector("#mesh-note").hidden'), false);
    assert.match(await evaluate('document.querySelector("#mesh-note").textContent'),
      /rebot_arm: .*WASM unavailable: Download/);
    assert.deepEqual(errors, []);
    blockKernel = false;
    bridge = spawn(resolve('target/debug/fore-figure8-bridge'), ['--simulate', '--port', '18553'],
      { stdio: 'ignore' });
    await call('Network.setBlockedURLs', { urls: ['https://*'] });
    await call('Page.navigate', { url: `http://127.0.0.1:${port}/?ws=ws://127.0.0.1:18553&select=1` });
    const liveStart = Date.now();
    while (!await evaluate('document.documentElement.dataset.state === "live" && document.documentElement.dataset.meshes === "ready"')) {
      assert.ok(Date.now() - liveStart < 300000, 'live bridge finishes loading');
      await sleep(100);
    }
    await evaluate('window.app=await import("./main.js");undefined');
    assert.equal(await evaluate('app.robots.list.every(r=>!r.capsuleOnly)'), true, 'live local meshes');
    assert.equal(await evaluate('document.querySelector("#delay").disabled'), false, 'live delay control');
    await screenshot('live-local-models');
    assert.deepEqual(errors, []);
  }
  // One take per invocation also supports slow software-rendered CI hosts.
  for (const layout of (process.env.FORE_TEST_GOLF_TAKE ? [process.env.FORE_TEST_GOLF_TAKE] : ['fore', 'fore-deaf'])) {
    const started = Date.now();
    await call('Page.navigate', { url: process.env.FORE_TEST_HOST_RECORDINGS
      ? `http://127.0.0.1:${port}/viewer/?recording=${layout}&replay=/target/trajectory-recordings/${layout}.jsonl.gz`
      : `http://127.0.0.1:${port}/?recording=${layout}` });
    while (!await evaluate('document.documentElement.dataset.state === "live" && document.documentElement.dataset.meshes === "ready"')) {
      assert.ok(Date.now() - started < 300000, `${layout} loads`);
      await sleep(100);
    }
    await evaluate('window.app=await import("./main.js");undefined');
    assert.equal(await evaluate('app.robots.list.every(r=>!r.capsuleOnly)'), true, `${layout} meshes`);
    if (process.env.FORE_TEST_HOST_RECORDINGS) {
      const frames = gunzipSync(await readFile(`target/trajectory-recordings/${layout}.jsonl.gz`))
        .toString().trim().split('\n').map(JSON.parse).filter(f => f.truth);
      const phases = [0.1, 8, 15.8].map(x => frames.find(f => f.truth.find(r => r.id === 21)?.pose.x >= x));
      assert.ok(phases.every(Boolean), 'host recording contains strike, mid-flight and encounter');
      const twoFrames = 'await new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))';
      await evaluate(`document.querySelector('#replay-play').click()`);
      for (const [i, frame] of phases.entries()) {
        const next = frames[Math.min(frames.indexOf(frame) + 1, frames.length - 1)];
        for (const [button, name] of [[0, 'truth'], [3, 'target'], [1, 'golfer']]) {
          const owner = name === 'golfer' ? 20 : 22;
          const expected = next.views.find(v => v.viewer === owner)?.neighbors.some(n => n.bounded && n.trajectory_cone) ?? false;
          if (i < 2) assert.equal(expected, layout === 'fore' || name === 'golfer');
          await evaluate(`document.querySelectorAll('#robot-list button')[${button}].click();
            document.querySelector('#replay-time').value=${frame.t - frames[0].t};
            document.querySelector('#replay-time').dispatchEvent(new Event('input'));${twoFrames}`);
          assert.equal(await evaluate('app.stage.trajectory.mesh.visible'),
            expected, `${layout} ${name} trajectory at phase ${i}`);
          if (expected) {
            assert.match(await evaluate('document.querySelector("#trajectory-label").textContent'),
              name === 'golfer' ? /golfer/ : /target/);
            if (i === 0) {
              await evaluate('window.savedTrajectoryGeometry=app.stage.trajectory.mesh.geometry');
              await evaluate(twoFrames);
              assert.equal(await evaluate('savedTrajectoryGeometry === app.stage.trajectory.mesh.geometry'), true,
                'paused animation frames reuse trajectory geometry');
            }
          }
          await screenshot(`${layout}-${['strike','mid-flight','encounter'][i]}-${name}`);
        }
      }
      assert.deepEqual(errors, []);
      continue;
    }

    assert.equal(await evaluate(`await (async () => {
      const { THREE } = await import('./runtime.js');
      return [20, 22].every(id => {
        const point = app.robots.byId.get(id).handle.getWorldPosition(new THREE.Vector3()).project(app.stage.camera);
        return Math.abs(point.x) < 0.9 && Math.abs(point.y) < 0.9;
      });
    })()`), true, 'default golf framing contains golfer and target');
    assert.equal(await evaluate('["club", "tee"].every(name => app.robots.byId.get(20).links.some(link => link.name === name))'), true, 'club and tee assembly');
    const twoFrames = 'await new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))';
    await evaluate(`document.querySelector('#replay-play').click();
      document.querySelector('#replay-time').value=${layout === 'fore' ? 4.8 : 5.2};
      document.querySelector('#replay-time').dispatchEvent(new Event('input'));${twoFrames}`);
    assert.match(await evaluate('document.querySelector("#caption").textContent'),
      layout === 'fore' ? /misses/ : /hit/);
    await evaluate(`window.golfCamera = app.stage.cinema.camera.toJSON();
      app.stage.resetView({ position: [16.5, 2, 4], target: [16.5, 0.7, 0] });
      document.querySelector('#reset-view').click();${twoFrames}`);
    assert.deepEqual(await evaluate('app.stage.cinema.camera.toJSON()'), await evaluate('golfCamera'), 'reset restores golf camera');
    const positions = await evaluate(`await (async () => {
      const { THREE } = await import('./runtime.js');
      return [20, 21, 22].map(id => app.robots.byId.get(id).handle.getWorldPosition(new THREE.Vector3()).project(app.stage.camera).toArray());
    })()`);
    assert.ok(positions.every(p => Math.abs(p[0]) < 0.9 && Math.abs(p[1]) < 0.9), 'golfer, ball and target in frame');
    assert.ok(positions[2][0] - positions[0][0] > 0.8, 'flight reads left to right');
    assert.equal(await evaluate('app.stage.world.getObjectByName("ball-trail").visible'), true, 'ground truth ball trail survives seeking');
    await screenshot(`${layout}-encounter`);
    // The full predicted tube is clearest just after strike. Deaf ground truth
    // deliberately has no target cone; select the golfer who actually holds it.
    await evaluate(`document.querySelector('#replay-time').value=3.55;
      document.querySelector('#replay-time').dispatchEvent(new Event('input'));${twoFrames}`);
    assert.equal(await evaluate('app.stage.trajectory.mesh.visible'), layout === 'fore', 'only listening target supplies ground-truth cone');
    if (layout === 'fore-deaf') {
      await evaluate(`document.querySelectorAll('#robot-list button')[3].click();${twoFrames}`);
      assert.equal(await evaluate('app.stage.trajectory.mesh.visible'), false, 'deaf target has no cone');
      await evaluate(`document.querySelectorAll('#robot-list button')[1].click();${twoFrames}`);
    }
    assert.equal(await evaluate('app.stage.trajectory.mesh.visible'), true, 'key image shows trajectory');
    assert.match(await evaluate('document.querySelector("#trajectory-label").textContent'), layout === 'fore' ? /target/ : /golfer/);
    await screenshot(`${layout}-key`);
    await evaluate(`document.querySelectorAll('#robot-list button')[0].click();${twoFrames}`);
    for (const time of [3.2, 4.2, 1]) {
      await evaluate(`document.querySelector('#replay-time').value=${time};
        document.querySelector('#replay-time').dispatchEvent(new Event('input'));${twoFrames}`);
      assert.equal(await evaluate(`await (async () => {
        const { THREE } = await import('./runtime.js');
        const points = app.stage.world.getObjectByName('ball-trail').geometry.attributes.position;
        return Array.from({length: points.count}, (_, i) => new THREE.Vector3().fromBufferAttribute(points, i)
          .multiplyScalar(1000).project(app.stage.camera)).every(p => Math.abs(p.x) < 0.9 && Math.abs(p.y) < 0.9);
      })()`), true, 'flight path stays framed through swing, apex and backward seek');
    }
    await evaluate(`document.querySelector('#replay-time').value=6;
      document.querySelector('#replay-time').dispatchEvent(new Event('input'));${twoFrames}`);
    assert.equal(await evaluate('app.robots.byId.get(21).marker.visible'), true, 'visible ball marker');
    assert.equal(await evaluate('app.robots.list.every(r=>!r.capsuleOnly)'), true, 'recorded end poses retain meshes');
    const target = await evaluate('app.robots.byId.get(22).current');
    if (layout === 'fore') {
      assert.ok(Math.abs(target.pose.y) > 0.3, 'rendered dodge');
      assert.equal(target.joints.fall, 0, 'dodge stays upright');
    } else {
      assert.equal(target.pose.y, 0, 'deaf target holds');
      assert.ok(target.joints.fall > 1.5, 'rendered fall');
    }
    await screenshot(layout);
    assert.deepEqual(errors, []);
  }
  console.log(process.env.FORE_TEST_GOLF_ONLY ? `browser: ${process.env.FORE_TEST_GOLF_TAKE ?? 'both'} recorded golf takes passed` : 'browser: assemblies, tree selection, 9 capsule assertions, 19 lifecycle assertions, controls, captions, corrupt STL, mesh/kernel fallback live local meshes and both recorded golf takes passed');
} finally {
  ws?.close();
  for (const process of [chrome, server, bridge].filter(Boolean)) {
    process.kill('SIGTERM');
    await new Promise(r => process.exitCode === null && process.signalCode === null ? process.once('exit', r) : r());
  }
  await rm(profile, { recursive: true, force: true });
}
