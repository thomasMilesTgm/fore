// The WebSocket to fore-bridge: connects, reconnects, and hands on the messages that are well
// formed. docs/design.md, "Bridge to viewer", describes them.

const RETRY_MS = 1500;
// The bridge sends 20 frames a second; this long without one means it has stalled.
const SILENT_MS = 2000;

const isList = Array.isArray;
const wellFormed = (frame) =>
  Number.isFinite(frame.t) && isList(frame.truth) && isList(frame.twins) && isList(frame.views) &&
  isList(frame.violations) && typeof frame.metrics === "object" && frame.metrics !== null;

const validHello = (s) => s && typeof s === "object" &&
  s.models && typeof s.models === "object" && !Array.isArray(s.models) &&
  Object.values(s.models).every(m => m && isList(m.joints) && m.joints.every(x => typeof x === "string") && isList(m.links) && m.links.every(x => typeof x === "string")) &&
  isList(s.robots) && s.robots.every(r => r && Number.isInteger(r.id) && typeof r.name === "string" && Object.hasOwn(s.models, r.model) && Number.isInteger(r.cell)) &&
  new Set(s.robots.map(r => r.id)).size === s.robots.length &&
  isList(s.cells) && s.cells.every(c => c && Number.isInteger(c.id) && typeof c.name === "string" && [c.x,c.y,c.w,c.d].every(Number.isFinite)) &&
  Number.isFinite(s.rate_hz) && s.rate_hz > 0 && Number.isFinite(s.max_delay_ms) && s.max_delay_ms >= 0;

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
