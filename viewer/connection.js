// The WebSocket to fore-bridge: connects, reconnects, and hands on the messages that are well
// formed. docs/design.md, "Bridge to viewer", describes them.

const RETRY_MS = 1500;
// The bridge sends 20 frames a second; this long without one means it has stalled.
const SILENT_MS = 2000;

const object = v => v !== null && typeof v === "object" && !Array.isArray(v);
const number = Number.isFinite;
const positive = v => number(v) && v >= 0;
const rate = v => number(v) && v > 0;
const uint = v => Number.isInteger(v) && v >= 0;
const string = v => typeof v === "string";
const bool = v => typeof v === "boolean";
const nullable = v => v === null || number(v);
const optional_positive = v => v === undefined || positive(v);
const vector = v => Array.isArray(v) && v.length === 3 && v.every(number);
const status = v => v === "live" || v === "stale";
const numbers = v => object(v) && Object.values(v).every(number);
const models = v => object(v) && Object.values(v).every(model);
const strings = v => Array.isArray(v) && v.every(string);
const uints = v => Array.isArray(v) && v.every(uint);
const capsules = v => Array.isArray(v) && v.every(capsule);
const neighbors = v => Array.isArray(v) && v.every(neighbor);
const truths = v => Array.isArray(v) && v.every(truth);
const twins = v => Array.isArray(v) && v.every(twin);
const views = v => Array.isArray(v) && v.every(view);
const violations = v => Array.isArray(v) && v.every(violation);
const robots = v => Array.isArray(v) && v.every(robot);
const cells = v => Array.isArray(v) && v.every(cell);
const pose = v => object(v) &&
  number(v.x) &&
  number(v.y) &&
  number(v.z) &&
  number(v.yaw);
const capsule = v => object(v) &&
  vector(v.a) &&
  vector(v.b) &&
  positive(v.radius) &&
  optional_positive(v.speed);
const robot = v => object(v) &&
  uint(v.id) &&
  string(v.name) &&
  string(v.model) &&
  uint(v.cell);
const cell = v => object(v) &&
  uint(v.id) &&
  string(v.name) &&
  number(v.x) &&
  number(v.y) &&
  number(v.w) &&
  number(v.d);
const model = v => object(v) &&
  strings(v.joints) &&
  strings(v.links);
export const coneAge = held => Object.hasOwn(held, "envelope_age_ms")
  ? held.envelope_age_ms : held.age_ms;

const trajectory = v => v === undefined || (object(v) &&
  ['ground', 'limit'].includes(v.end) && Array.isArray(v.samples) &&
  v.samples.length >= 2 && v.samples.length <= 401 &&
  v.samples.every(s => Array.isArray(s) && s.length === 5 && s.every(number) && s[0] >= 0 && s[4] >= 0));

const neighbor = v => object(v) &&
  uint(v.id) &&
  uint(v.seq) &&
  bool(v.bounded) &&
  nullable(v.age_ms) &&
  (v.envelope_age_ms === undefined || nullable(v.envelope_age_ms)) &&
  nullable(v.delay_ms) &&
  positive(v.injected_ms) &&
  nullable(v.gap_mm) &&
  capsules(v.capsules) &&
  trajectory(v.trajectory_cone);
const view = v => object(v) &&
  uint(v.viewer) &&
  neighbors(v.neighbors);
const twin = v => object(v) &&
  uint(v.id) &&
  uint(v.seq) &&
  capsules(v.capsules);
const truth = v => object(v) &&
  uint(v.id) &&
  string(v.name) &&
  string(v.model) &&
  uint(v.cell) &&
  uints(v.members) &&
  status(v.status) &&
  pose(v.pose) &&
  numbers(v.joints);
const violation = v => object(v) &&
  uint(v.viewer) &&
  uint(v.robot) &&
  string(v.link) &&
  uint(v.count) &&
  number(v.worst_mm) &&
  number(v.last_t);
const metrics = v => object(v) &&
  uint(v.cap_passed) &&
  uint(v.cap_uncertain) &&
  uint(v.leaves) &&
  uint(v.belief_violations) &&
  uint(v.belief_uncertain) &&
  uint(v.belief_passed) &&
  uint(v.dropped) &&
  uint(v.checked) &&
  uint(v.violations) &&
  uint(v.unchecked) &&
  uint(v.messages_per_s) &&
  uint(v.invalid) &&
  nullable(v.worst_margin_mm);
const frame = v => object(v) &&
  positive(v.t) &&
  truths(v.truth) &&
  twins(v.twins) &&
  views(v.views) &&
  metrics(v.metrics) &&
  violations(v.violations);
const hello = v => object(v) &&
  (v.claim_check === undefined || v.claim_check === "golf_displacement") &&
  models(v.models) &&
  robots(v.robots) &&
  cells(v.cells) &&
  rate(v.rate_hz) &&
  positive(v.max_delay_ms);
export const wellFormed = v => frame(v) && v.views.every(view =>
  view.neighbors.every(n => !n.bounded || positive(coneAge(n))));
export const validHello = v => hello(v) &&
  v.robots.every(r => Object.hasOwn(v.models, r.model)) &&
  new Set(v.robots.map(r => r.id)).size === v.robots.length;

// handlers: onState("connecting" | "open" | "silent" | "closed"), onHello(scene), onFrame(frame).
// Returns { send(command) }, which is true when the command left.
export function connect(url, handlers) {
  let socket = null;
  let watchdog = 0;
  let warned = false;
  let greeted = false;

  const warnOnce = (what, detail) => {
    if (!warned) console.warn(`fore viewer: ${what}; ignoring it and any like it`, detail);
    warned = true;
  };
  const expectFrames = () => {
    clearTimeout(watchdog);
    watchdog = setTimeout(() => handlers.onState("silent"), SILENT_MS);
  };

  function open() {
    greeted = false;
    handlers.onState("connecting");
    try {
      socket = new WebSocket(url);
    } catch (error) {
      console.error(`fore viewer: ${url} is not a WebSocket address`, error);
      handlers.onState("closed");
      return;
    }
    socket.onmessage = (event) => {
      let message;
      try {
        message = JSON.parse(event.data);
      } catch (error) {
        return warnOnce("a message from the bridge is not JSON", error);
      }
      if (message === null || typeof message !== "object") {
        warnOnce("a message from the bridge is not an object", message);
      } else if (message.hello) {
        if (!validHello(message.hello)) return warnOnce("invalid hello", message.hello);
        greeted = true;
        handlers.onState("open");
        handlers.onHello(message.hello);
        expectFrames();
      } else if (message.error) {
        handlers.onError?.(String(message.error));
      } else if (greeted && wellFormed(message)) {
        expectFrames();
        handlers.onFrame(message);
      } else {
        warnOnce("a frame from the bridge is missing fields", message);
      }
    };
    socket.onclose = () => {
      clearTimeout(watchdog);
      socket = null;
      handlers.onState("closed");
      setTimeout(open, RETRY_MS);
    };
  }
  open();

  return {
    send(command) {
      if (!socket || socket.readyState !== WebSocket.OPEN) return false;
      socket.send(JSON.stringify(command));
      return true;
    },
  };
}
