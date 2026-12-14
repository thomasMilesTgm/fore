// The viewer: ground truth from fore-bridge, and any one robot's view of its neighbors.
//
// Page parameters, all optional:
//   ws=ws://host:port   the bridge's WebSocket (default: port 8124 on the page's host)
//   select=arm-a1       start in that robot's view, by name or id
//   delay=120           set the selected robot's injected delay, in milliseconds, on connecting
//   geometry=meshes|overlay|collision|capsules  how to draw robots
//   follow              start with "Follow selected" on
//   cam=x,y,z,tx,ty,tz  camera position and target, in three.js coordinates (Y up)
//
// For scripts that drive the page: <html data-state> is loading, connecting, waiting, live,
// disconnected or failed, and <html data-drawn> appears once robots are on screen.

import * as THREE from "three";
import { Capsules, Fog, TWIN_COLOR, ageColor } from "./cones.js";
import { playRecording } from "./replay.js";
import { connect, coneAge } from "./connection.js";
import { meshMetrics, downloadProgress } from "./robot-model.js";
import { Robots, loadModels } from "./robots.js";
import { createStage } from "./scene.js";
import { Labels, createUi } from "./ui.js";

const DEFAULT_PORT = 8124;
// Readouts change a few times a second: fast enough to follow, slow enough to read.
const FRAMES_PER_READOUT = 4;
const CONE_ALPHA = 0.9;
const TWIN_ALPHA = 0.55;
// Capsules wider than this radius, in metres, fade toward WIDE_ALPHA of their strength.
const WIDE_RADIUS = 0.3;
const WIDE_ALPHA = 0.12;
// The most capsules on screen: five robots of up to 30 each, with room to spare.
const MAX_CAPSULES = 256;
// A pointer that moves less than this between press and release, in pixels, is a click.
const CLICK_SLOP = 5;

const root = document.documentElement;
root.dataset.state = "connecting";
const params = new URLSearchParams(location.search);
const url = params.get("ws") ?? `ws://${location.hostname || "localhost"}:${DEFAULT_PORT}`;

const scratchColor = new THREE.Color();
const ui = createUi(
  { onSelect: select, onDelay: sendDelay, onFollow: (on) => { following = on; }, onMode: (mode) => { robots.mode = mode; }, onReset: () => stage.resetView() },
  (ms) => `#${ageColor(ms, scratchColor).getHexString()}`,
);

let stage;
try {
  stage = createStage();
} catch (error) {
  ui.setLink("failed", "No 3D");
  ui.setNotice({ title: "This browser could not start WebGL", lines: [String(error.message ?? error), "The viewer needs WebGL 2. Try a current Chrome, Firefox or Safari with hardware acceleration on."] });
  throw error;
}
if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) stage.cinema.motionSmoothing = "none";
if (params.has("cam")) {
  const c = params.get("cam").split(",").map(Number);
  if (c.length === 6 && c.every(Number.isFinite)) stage.resetView({ position: c.slice(0, 3), target: c.slice(3) });
}

const robots = new Robots(stage.world, (robot, reason) => {
  const note = document.getElementById('mesh-note');
  note.hidden = false;
  note.textContent = `${robot.name}: ${reason} · using published capsules`;
});
const capsules = new Capsules(stage.world, MAX_CAPSULES);
const fog = new Fog(stage.world, 8);
const labels = new Labels();
const templates = new Map();
const tags = new Map();
const litCells = new Set();

let hello = null;
// Whether the robots of `hello` are built and can be posed.
let built = false;
let from = null, to = null;
let framesSeen = 0;
let selected = null;
let everClosed = false;
let following = params.has("follow");
const geometryMode = params.get("geometry") ?? (["fore", "fore-deaf"].includes(params.get("recording")) ? "meshes" : "overlay");
robots.mode = ["meshes", "overlay", "collision", "capsules"].includes(geometryMode) ? geometryMode : "meshes";
let delayPending = params.has("delay") ? Number(params.get("delay")) : null;
document.getElementById("follow").checked = following;
document.getElementById("geometry-mode").value = robots.mode;

let recorded = false;
let replayAlpha = 0;
let ballHistory = [];
let replayControl = null;
let replayFailed = false;
let link = { send: () => false };
function replayError(error) {
  replayFailed = true;
  from = to = null;
  ui.setLink("failed", "Replay failed");
  ui.setNotice({ title: "Could not play recording", lines: [error.message] });
}
function prepareFrame(frame) {
    frame.truthById = new Map(frame.truth.map((robot) => [robot.id, robot]));
    frame.twinsById = new Map(frame.twins.map((twin) => [twin.id, twin]));
    frame.viewsByViewer = new Map(frame.views.map((view) => {
      view.byId = new Map(view.neighbors.map((neighbor) => [neighbor.id, neighbor]));
      return [view.viewer, view];
    }));
}
const handlers = {
  onRecording(frames) {
    const ball = hello.robots.find(robot => robot.model === "golf-ball");
    ballHistory = ball ? frames.flatMap(frame => {
      const pose = frame.truth.find(robot => robot.id === ball.id)?.pose;
      return pose ? [{ t: frame.t, point: [pose.x, pose.y, pose.z] }] : [];
    }) : [];
  },
  onPosition(alpha) { replayAlpha = alpha; },
  onReplayError: replayError,
  onSeek() { from = to = null; framesSeen = 0; },
  onState(state) {
    if (state === "closed") {
      everClosed = true;
      from = to = null;
      for (const robot of robots.list) { robots.dress(robot, "faint", true); labels.place(robot.id, null); }
      for (const tag of document.querySelectorAll("#robot-list .where")) tag.textContent = "stale";
      delayPending = params.has("delay") ? Number(params.get("delay")) : null;
      ui.setLink("disconnected", "Not connected · retrying");
      ui.setNotice({
        title: "Not connected to fore-bridge",
        lines: [`Connection to ${url} failed or closed. The browser cannot distinguish a stopped bridge from an Origin refusal (403). Open this page through localhost or 127.0.0.1. Last poses are stale. Start locally with:`],
        commands: ["cargo run -p fore-launch -- five viewer --simulate    # simulated robots, no other setup", "cargo run -p fore-launch -- five viewer               # the robots on the QNX nodes"],
        after: ["This page reconnects by itself."],
      });
    } else if (state === "connecting" && !everClosed) {
      ui.setLink("connecting", "Connecting");
    } else if (state === "silent") {
      ui.setLink("waiting", "Connected · the bridge has gone quiet");
    }
  },
  onError(message) { ui.setNotice({ title: "Command refused", lines: [message] }); },
  onHello(scene) {
    hello = scene;
    recorded = Boolean(scene.recorded);
    if (recorded) delayPending = null;
    document.getElementById("delay").disabled = recorded;
    document.getElementById("recorded-note").hidden = !recorded;
    built = false;
    from = to = null;
    ui.setLink("waiting", "Connected");
    ui.setScene(scene);
    labels.reset(scene.robots);
    stage.setFixtures(scene.fixtures ?? []);
    stage.setCells(scene.cells ?? []);
    if ((scene.fixtures?.length || scene.cells?.some(c => c.name === "FORE")) && !params.has("cam")) stage.resetView();
    stage.setBox(null, null, 0);
    const wanted = params.get("select");
    const start = scene.robots.find((robot) => robot.name === wanted || String(robot.id) === wanted);
    if (start && selected === null) select(start.id);
    build(scene);
  },
  onFrame(frame, next) {
    prepareFrame(frame);
    if (next) {
      prepareFrame(next);
      from = frame;
      to = next;
      readouts(frame);
      return;
    }
    frame.at = performance.now();
    if (to && frame.t > to.t) {
      const t = Math.min(1, Math.max(0, (frame.at - to.at) * hello.rate_hz / 1000));
      const blend = (current, previous) => ({ ...current, capsules: current.capsules.map((c, i) => {
        const a = previous?.capsules.length === current.capsules.length ? previous.capsules[i] : c;
        const lerp = (x, y) => x + (y - x) * t;
        return { ...c, a: c.a.map((x, j) => lerp(a.a[j], x)),
          b: c.b.map((x, j) => lerp(a.b[j], x)), radius: Math.max(a.radius, c.radius) };
      }) });
      const snapshot = robots.snapshot(to);
      snapshot.twinsById = new Map([...to.twinsById].map(([id, c]) => [id, blend(c, from.twinsById.get(id))]));
      snapshot.viewsByViewer = new Map([...to.viewsByViewer].map(([id, view]) => [id, {
        ...view, byId: new Map([...view.byId].map(([robot, c]) =>
          [robot, blend(c, from.viewsByViewer.get(id)?.byId.get(robot))])),
      }]));
      from = snapshot;
    } else from = frame;
    to = frame;
    if (recorded || framesSeen++ % FRAMES_PER_READOUT === 0) readouts(frame);
    if (delayPending !== null && selected !== null && Number.isFinite(delayPending)) {
      sendDelay(selected, delayPending);
      ui.presetDelay(selected, delayPending);
      delayPending = null;
    }
  },
};
const local = ["localhost", "127.0.0.1", "[::1]"].includes(location.hostname);
const replayUrl = params.get("replay") ?? (["demo", "figure8", "fore", "fore-deaf"].includes(params.get("recording"))
  ? `recordings/${params.get("recording")}.jsonl.gz` : null) ?? (!local && !params.has("live") && !params.has("ws")
  ? "recordings/demo.jsonl.gz" : null);
if (replayUrl) {
  playRecording(replayUrl, handlers).then(control => { replayControl = control; }).catch(replayError);
} else link = connect(url, handlers);

// Loads the meshes a scene needs and builds its robots. Only the models can fail here.
let building = Promise.resolve();
function build(scene) {
  building = building.then(() => buildScene(scene)).catch(error => {
    ui.setNotice({ title: "Robot models unavailable", lines: [error.message] });
  });
}
async function buildScene(scene) {
  if (scene !== hello) return;
  // Published capsules can be drawn while the optional meshes are still loading.
  delete root.dataset.meshes;
  robots.reset(scene.robots);
  built = true;
  ui.setNotice({ title: "Loading the robot models…" });
  const missing = Object.keys(scene.models ?? {}).filter((name) => !templates.has(name));
  const note = document.getElementById("mesh-note");
  note.hidden = false;
  note.textContent = "Loading robot meshes · published capsules remain visible";
  const showProgress = () => {
    note.textContent = `Loading · WASM ${downloadProgress.wasm.toLocaleString()} bytes received`
      + ` · meshes ${downloadProgress.meshes.toLocaleString()} bytes received`
      + ` · ${downloadProgress.done}/${downloadProgress.total} meshes ready; published capsules remain visible`;
  };
  window.addEventListener('mesh-progress', showProgress);
  showProgress();
  const failures = new Map();
  for (const [name, template] of templates) await robots.install(name, template);
  await loadModels(missing, async (name, template) => {
    templates.set(name, template);
    if (scene !== hello || replayFailed) return;
    await robots.install(name, template);
    requestAnimationFrame(() => { meshMetrics.firstVisibleMs ??= performance.now(); });
  }, (name, error) => failures.set(name, error.message));
  window.removeEventListener('mesh-progress', showProgress);
  if (scene !== hello || replayFailed) return;
  const unavailable = [...new Set(robots.list.filter(r => r.capsuleOnly).map(r => r.model))];
  note.hidden = unavailable.length === 0;
  note.textContent = unavailable.map(name =>
    `${name}: ${failures.get(name) ?? robots.list.find(r => r.model === name && r.failure)?.failure ?? 'Meshes unavailable'} · using published capsules`).join('; ');
  // Start with all robot names visible; Cinema owns expansion, keyboard navigation and selection.
  const focused = document.activeElement;
  for (const row of document.querySelectorAll('#assembly [aria-level="1"][aria-expanded="true"]')) {
    row.querySelector('.golf-assembly-chevron').click();
  }
  focused?.focus();
  requestAnimationFrame(() => { meshMetrics.allReadyMs = performance.now(); });
  built = true;
  root.dataset.meshes = "ready";
  ui.setNotice(null);
}

function select(id) {
  selected = id;
  ui.select(id);
  if (to) readouts(to);
}

function sendDelay(id, ms) {
  if (recorded) return;
  link.send({ delay: { robot: id, ms } });
}

// What changes a few times a second: the panels, the name tags, the link's state.
function readouts(frame) {
  ui.update(frame);
  if (built) {
    const quiet = frame.truth.length === 0;
    ui.setLink(quiet ? "waiting" : "live", recorded ? "Recorded run" : quiet ? "Connected · no robot heard yet" : hello.simulated ? "Live · simulated robots" : "Live · QNX nodes");
    ui.setNotice(quiet ? {
      title: "Connected, but no robot has been heard",
      lines: ["The bridge is listening on the nodes' network and nothing is publishing ground truth. Start the robots on the QNX nodes (SETUP.md), or see the whole thing with simulated robots:"],
      commands: ["cargo run -p fore-launch -- five viewer --simulate"],
    } : null);
  }
  const view = selected === null ? null : frame.viewsByViewer.get(selected);
  for (const robot of hello.robots) {
    const truth = frame.truthById.get(robot.id);
    let text = robot.name, style = "";
    const failing = frame.violations.some((v) => v.robot === robot.id && frame.t - v.last_t < 1);
    if (truth?.status === "stale") text += " · stale";
    if (failing) {
      text += " · outside its cone";
      style = "bad";
    } else if (robot.id === selected) {
      style = "self";
    } else if (selected !== null) {
      const held = view?.byId.get(robot.id);
      if (held?.bounded && held.capsules.length > 0) {
        text += ` · ${coneAge(held).toFixed(0)} ms ${Object.hasOwn(held, "envelope_age_ms") ? "peak" : "instant"}`;
      } else {
        text += held?.bounded ? " · state not heard by the bridge" : held ? " · no age bound" : " · not heard";
        style = "fog";
      }
    }
    tags.set(robot.id, { text, style });
  }
}

// Draws one robot's capsules, each eased from where the frame before had it.
function drawCapsules(now, before, t, color, alpha) {
  const same = before && before.capsules.length === now.capsules.length;
  for (let i = 0; i < now.capsules.length; i++) {
    // A wide cone is drawn thinner, so that what stands inside it can still be seen.
    const thin = Math.max(WIDE_ALPHA, Math.min(1, (WIDE_RADIUS / now.capsules[i].radius) ** 1.5));
    capsules.add(same ? before.capsules[i] : now.capsules[i], now.capsules[i], t, color, alpha * thin);
  }
}

const point = new THREE.Vector3();
const coneColor = new THREE.Color();
const trajectoryLabel = document.getElementById("trajectory-label");

function draw(now, dt) {
  capsules.begin();
  fog.begin();
  if (built && to) {
    const t = replayUrl ? replayAlpha : Math.min(1, Math.max(0, (now - to.at) * (hello.rate_hz ?? 20) / 1000));
    robots.pose(from, to, t);
    stage.setBox(from?.box_event, to.box_event, t);
    const time = from.t + (to.t - from.t) * t;
    const ball = robots.list.find(robot => robot.model === "golf-ball");
    const recent = selected === null ? ballHistory.filter(p => p.t <= time && p.t >= time - 2).map(p => p.point) : [];
    if (recent.length && ball?.heard) recent.push(ball.marker.position.toArray());
    stage.setBallTrail(recent);
    const view = selected === null ? undefined : to.viewsByViewer.get(selected);
    const viewBefore = selected === null ? undefined : from.viewsByViewer.get(selected);
    const trajectoryOwner = selected ?? 22;
    const trajectoryView = to.viewsByViewer.get(trajectoryOwner);
    const trajectoryHeld = trajectoryView?.neighbors?.find(n => n.trajectory_cone);
    stage.trajectory.set(trajectoryHeld?.bounded ? trajectoryHeld.trajectory_cone : null);
    const trajectoryText = stage.trajectory.mesh.visible
      ? `${robots.byId.get(trajectoryOwner)?.name ?? trajectoryOwner}'s trajectory cone · conditional flight ${trajectoryHeld.trajectory_cone.end === "ground" ? "to ground" : "(display limit)"}`
      : "";
    if (trajectoryLabel.textContent !== trajectoryText) trajectoryLabel.textContent = trajectoryText;
    litCells.clear();
    for (const robot of robots.list) {
      if (!robot.heard) continue;
      const twin = robots.mode === "overlay" && !robot.capsuleOnly && to.twinsById.get(robot.id);
      if (twin) drawCapsules(twin, from.twinsById.get(robot.id), t, TWIN_COLOR, TWIN_ALPHA);
      if (selected === null || robot.id === selected) {
        robots.dress(robot, selected === null ? "solid" : "self");
        if (robot.id === selected) {
          for (const cell of to.truthById.get(robot.id)?.members ?? []) litCells.add(cell);
          stage.mark(robot.x, robot.y);
        }
        continue;
      }
      const held = view?.byId.get(robot.id);
      if (held?.bounded && held.capsules.length > 0) {
        robots.dress(robot, "ghost");
        if (["overlay", "capsules"].includes(robots.mode) || held.trajectory_cone) drawCapsules(held, viewBefore?.byId.get(robot.id), t, ageColor(coneAge(held), coneColor), CONE_ALPHA);
      } else {
        robots.dress(robot, "faint");
        fog.add(robot.x, robot.y, robot.height);
      }
    }
    stage.lightCells(selected === null ? null : litCells);
    if (selected === null || !robots.byId.get(selected)?.heard) stage.mark(null);

    const rect = document.getElementById('scene').getBoundingClientRect();
    const w = rect.width, h = rect.height;
    for (const robot of robots.list) {
      const tag = tags.get(robot.id);
      point.set(robot.x * 1000, robot.y * 1000, (robot.height + 0.1) * 1000).project(stage.camera);
      const shown = robot.heard && tag && point.z < 1 && Math.abs(point.x) < 1.1 && Math.abs(point.y) < 1.1;
      if (shown) labels.place(robot.id, rect.left + (point.x + 1) * w / 2, rect.top + (1 - point.y) * h / 2, tag.text, tag.style);
      else labels.place(robot.id, null);
    }
    const followed = following && selected !== null && robots.byId.get(selected);
    if (followed && followed.heard) stage.follow(point.set(followed.x * 1000, followed.y * 1000, 450), dt);
    if (!root.dataset.drawn && robots.list.some((robot) => robot.heard)) root.dataset.drawn = "true";
  }
  capsules.end();
  fog.end();
  stage.cinema.redraw();
}

// Clicking a robot selects it.
const canvas = document.getElementById("scene");
const raycaster = new THREE.Raycaster();
const pointer = new THREE.Vector2();
let pressedAt = null;
function robotUnder(event) {
  const rect = document.getElementById('scene').getBoundingClientRect();
  pointer.set(((event.clientX - rect.left) / rect.width) * 2 - 1,
    1 - ((event.clientY - rect.top) / rect.height) * 2);
  raycaster.setFromCamera(pointer, stage.camera);
  return robots.pick(raycaster);
}
canvas.addEventListener("pointerdown", (event) => { pressedAt = [event.clientX, event.clientY]; }, true);
canvas.addEventListener("pointerup", (event) => {
  if (!pressedAt || Math.hypot(event.clientX - pressedAt[0], event.clientY - pressedAt[1]) > CLICK_SLOP) return;
  const id = robotUnder(event);
  if (id !== null) select(id);
}, true);
// Cinema picks every mesh under the pointer on each plain move (its face hover), which stalls the
// page on robot meshes. Plain moves stop above the scene; drags still reach Cinema's controls.
let hover = null;
canvas.parentElement.addEventListener("pointermove", (event) => {
  if (event.buttons !== 0 || !canvas.contains(event.target)) return;
  event.stopImmediatePropagation();
  if (hover === null) requestAnimationFrame(() => {
    canvas.classList.toggle("pick", robotUnder(hover) !== null);
    hover = null;
  });
  hover = event;
}, true);

let last = performance.now();
let failed = false;
function animate() {
  const now = performance.now();
  try {
    draw(now, (now - last) / 1000);
  } catch (error) {
    // One bad frame must not stop the picture; say so once.
    if (replayUrl) {
      if (replayControl) replayControl.stop(error);
      else replayError(error);
    }
    if (!failed) console.error("fore viewer: could not draw a frame", error);
    failed = true;
  }
  last = now;
  requestAnimationFrame(animate);
}
requestAnimationFrame(animate);

// Browser integration tests inspect the renderer and robot state through module exports.
export { stage, robots };
