import { captionAt, loadCaptions } from "./captions.js";
import { validHello, wellFormed } from "./connection.js";

export function parseRecording(text) {
  const lines = text.trimEnd().split(/\r?\n/);
  const { hello } = JSON.parse(lines.shift());
  if (!validHello(hello)) throw new Error("Recording has no valid hello");
  const frames = lines.map((line, i) => {
    try {
      const frame = JSON.parse(line);
      if (!wellFormed(frame)) throw new Error("invalid nested fields");
      return frame;
    } catch (error) {
      throw new Error(`Invalid frame ${i + 1}: ${error.message}`);
    }
  });
  if (!frames.length) throw new Error("Recording needs frames with increasing times");
  const unordered = frames.findIndex((f, i) => i > 0 && f.t <= frames[i - 1].t);
  if (unordered !== -1) throw new Error(`Invalid frame ${unordered + 1}: times must be increasing`);
  return { hello, frames };
}

export class Playback {
  constructor(recording) {
    Object.assign(this, recording);
    this.start = this.frames[0].t;
    this.duration = this.frames.at(-1).t - this.start;
    this.period = this.frames.length > 1 ? this.frames.at(-1).t - this.frames.at(-2).t : 0.05;
    this.time = 0;
    this.speed = 1;
    this.playing = true;
  }
  seek(seconds) { this.time = Math.max(0, Math.min(this.duration, seconds)); }
  advance(seconds) {
    if (this.playing) this.time = (this.time + seconds * this.speed) % (this.duration + this.period);
    return this.frame();
  }
  index() {
    let lo = 0, hi = this.frames.length;
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      if (this.frames[mid].t <= this.start + this.time) lo = mid + 1;
      else hi = mid;
    }
    return Math.max(0, lo - 1);
  }
  frame() { return this.frames[this.index()]; }
  sample() {
    const index = this.index();
    const from = this.frames[index], to = this.frames[Math.min(index + 1, this.frames.length - 1)];
    const alpha = from === to ? 0 : (this.start + this.time - from.t) / (to.t - from.t);
    return { from, to, alpha };
  }
}

export async function playRecording(url, handlers) {
  let captions = [];
  loadCaptions(url).then(loaded => { captions = loaded; });
  const caption = document.getElementById("caption");
  const response = await fetch(url);
  if (!response.ok) throw new Error(`Recording: HTTP ${response.status} (${url})`);
  const stream = response.body.pipeThrough(new DecompressionStream("gzip"));
  const reader = stream.getReader();
  const chunks = [];
  let size = 0;
  const maxBytes = 256 * 1024 * 1024;
  while (true) {
    const { done, value } = await reader.read();
    if (done) break;
    size += value.length;
    if (size > maxBytes) { await reader.cancel(); throw new Error("Recording exceeds 256 MiB decoded"); }
    chunks.push(value);
  }
  const player = new Playback(parseRecording(await new Blob(chunks).text()));
  handlers.onHello({ ...player.hello, recorded: true });
  handlers.onRecording?.(player.frames);
  const panel = document.getElementById("replay-controls");
  panel.hidden = false;
  const play = document.getElementById("replay-play");
  const seek = document.getElementById("replay-time");
  const speed = document.getElementById("replay-speed");
  const stamp = document.getElementById("replay-stamp");
  seek.max = player.duration;
  let previous = null;
  function show(force = false) {
    const currentCaption = captionAt(captions, player.time);
    caption.textContent = currentCaption.text;
    caption.style.opacity = currentCaption.opacity;
    const frame = player.frame();
    if (force || frame !== previous) {
      // The live handler attaches render caches; keep the stored frames immutable.
      const sample = player.sample();
      handlers.onFrame(structuredClone(sample.from), structuredClone(sample.to));
      previous = frame;
    }
    handlers.onPosition(player.sample().alpha);
    seek.value = Math.min(player.duration, player.time);
    stamp.textContent = `${Math.min(player.duration, player.time).toFixed(1)} / ${player.duration.toFixed(1)} s`;
  }
  const intro = document.getElementById("intro");
  let before = null;
  // Reset even if the dialog closes before another animation frame runs.
  const observer = new MutationObserver(() => { before = null; });
  observer.observe(intro, { attributes: true, attributeFilter: ["open"] });
  let stopped = false;
  const stop = (error) => {
    observer.disconnect();
    stopped = true;
    player.playing = false;
    play.disabled = seek.disabled = speed.disabled = true;
    handlers.onReplayError(new Error(`Recording frame ${player.index() + 1}: ${error.message}`));
  };
  const guard = action => (...args) => {
    if (stopped) return;
    try { action(...args); } catch (error) { stop(error); }
  };
  play.onclick = guard(() => { player.playing = !player.playing; play.textContent = player.playing ? "Pause" : "Play"; });
  seek.oninput = guard(() => { player.seek(Number(seek.value)); handlers.onSeek(); show(true); });
  speed.onchange = guard(() => { player.speed = Number(speed.value); });
  guard(show)();
  const tick = guard(now => {
    const oldTime = player.time;
    if (!intro.open) player.advance(before === null ? 0 : Math.max(0, now - before) / 1000);
    if (player.time < oldTime) handlers.onSeek();
    before = intro.open ? null : now;
    show();
    if (!stopped) requestAnimationFrame(tick);
  });
  if (!stopped) requestAnimationFrame(tick);
  return { stop };
}
