// Host process smoke test. Run from the repository root after cargo build --workspace --features bridge --bins.
import { spawn } from 'node:child_process';
import { openSync, closeSync, mkdirSync } from 'node:fs';
import assert from 'node:assert/strict';

const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
if (process.env.FORE_RECORD_DIR) mkdirSync(process.env.FORE_RECORD_DIR, { recursive: true });
const logs = `target/fore-live-${process.pid}`;
mkdirSync(logs, { recursive: true });
for (const [take, layout] of ['fore', 'fore-deaf'].entries()) {
  const children = [];
  let ws, last, invalidTrajectory = false;
  const trajectoryViewers = new Set();
  const start = (bin, args, label) => {
    const fd = openSync(`${logs}/${layout}-${label}.log`, 'w');
    const child = spawn(`target/debug/${bin}`, args, { stdio: ['ignore', fd, fd] });
    closeSync(fd);
    children.push(child);
    return child;
  };
  try {
    const kinds = ['golfer', 'golf-ball', 'target'];
    const poses = ['-0.24483505,-0.17275,0', '0,0,0', '16.5,0,3.1415927'];
    const expected = kinds.flatMap((kind, i) => ['--expect', `${20 + i}@${kind}@${poses[i]}`]);
    const port = 30600 + take * 100;
    const common = i => [
      '--id', String(20 + i), '--model', kinds[i], '--cell', '0',
      '--interface', '127.0.0.1', '--bus-port', String(port + 10 + i),
      '--name', `fore-live-${process.pid}-${take}-${20 + i}`,
    ];
    for (let i = 0; i < 3; i++) {
      const peers = kinds.flatMap((_, j) => i === j ? [] : ['--peer', `${20 + j}@127.0.0.1:${port + j}`]);
      start('fored', [...common(i), '--config', 'demos/golf/daemon.json', ...(take === 1 && i === 2 ? ['--ignore', '21'] : []), '--port', String(port + i), ...expected, ...peers], `daemon-${20 + i}`);
    }
    start('fore-golf-bridge', ['--layout', layout, '--interface', '127.0.0.1', '--port', String(port + 20),
      ...(process.env.FORE_RECORD_DIR ? ['--record', `${process.env.FORE_RECORD_DIR}/${layout}.jsonl.gz`] : [])], 'bridge');
    await sleep(2000);
    // Cold model loading can take longer than the scene itself. Wait for the actual server.
    for (let tries = 0; tries < 600; tries++) {
      try {
        ws = new WebSocket(`ws://127.0.0.1:${port + 20}`);
        await new Promise((resolve, reject) => { ws.onopen = resolve; ws.onerror = reject; });
        break;
      } catch {
        ws?.close(); ws = undefined;
        await sleep(100);
      }
    }
    assert.ok(ws, 'bridge connection');
    ws.onmessage = event => {
      const frame = JSON.parse(event.data);
      if (frame.truth) last = frame;
      for (const view of frame.views ?? []) {
        for (const neighbor of view.neighbors) {
          if (neighbor.trajectory_cone) {
            trajectoryViewers.add(view.viewer);
            invalidTrajectory ||= neighbor.id !== 21 || neighbor.trajectory_cone.end !== 'ground'
              || neighbor.trajectory_cone.samples.length > 401;
          }
        }
      }
    };
    // Start motion only once the bridge is ready, so cold model loading cannot miss the strike.
    for (let i = 0; i < 3; i++) start('fore-golf-robot', [...common(i), '--layout', layout], `robot-${20 + i}`);
    // Cold model loading happens before controllers publish. Wait for samples from every
    // controller, then measure the same 16-second motion window as before.
    for (let tries = 0; tries < 600 && !(last?.truth?.length === 3 && last.truth.every(r => r.status === 'live')); tries++) {
      assert.ok(children.every(child => child.exitCode === null), 'processes alive during startup');
      await sleep(100);
    }
    assert.ok(last?.truth?.length === 3 && last.truth.every(r => r.status === 'live'), 'all controllers published after model loading');
    await sleep(16000);
    assert.ok(children.every(child => child.exitCode === null), 'all controller processes alive');
    assert.ok(last, 'received live frames');
    assert.equal(invalidTrajectory, false, 'ball trajectories end at ground within the sample cap');
    assert.deepEqual([...trajectoryViewers].sort(), take === 0 ? [20, 22] : [20], 'each actual ball receiver gets a trajectory');
    const target = last.truth.find(robot => robot.id === 22);
    const ball = last.truth.find(robot => robot.id === 21);
    console.log(layout, JSON.stringify({
      target_y: target.pose.y, fall: target.joints.fall, ball_x: ball.pose.x, metrics: last.metrics,
    }));
    assert.ok(last.metrics.checked > 1000, 'live claim checks ran');
    assert.equal(last.metrics.invalid, 0);
    assert.equal(last.metrics.violations, 0);
    assert.equal(last.metrics.belief_violations, 0);
    if (take === 0) {
      assert.ok(Math.abs(target.pose.y) > 0.2);
      assert.equal(target.joints.fall, 0);
    } else {
      assert.ok(target.joints.fall > 1.5);
      assert.equal(target.pose.y, 0);
    }
  } finally {
    ws?.close();
    await Promise.all(children.map(async child => {
      if (child.exitCode === null && child.signalCode === null) {
        child.kill('SIGTERM');
        await new Promise(resolve => child.once('exit', resolve));
      }
    }));
  }
}
