import { coneAge } from "./connection.js";

// The panels around the scene: whose view, the claim, the selected robot's neighbors, notices.
//
// Text is written only when it changes, and nothing that changes many times a second is
// announced to a screen reader.

const el = (id) => document.getElementById(id);
const make = (tag, className, text) => {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
};
// Sets an element's text, or one of its properties, unless it already has that value.
const write = (node, text, property = "textContent") => {
  if (node[property] !== text) node[property] = text;
};
const count = new Intl.NumberFormat("en-US");

// A state this old or older is called stale. It is still safe: its cone is just wide.
const STALE_MS = 100;
// After the slider is moved, the robot's own report of its delay is ignored for this long, so
// that the slider does not jump back while the command is on its way.
const SLIDER_SETTLE_MS = 1000;

export const length = (mm) => {
  const size = Math.abs(mm);
  if (size > 0 && size < 0.0005) return `${mm.toExponential(2)} mm`;
  if (size < 1) return `${(mm * 1000).toFixed(0)} µm`;
  return size < 1000 ? `${mm.toFixed(size < 10 ? 1 : 0)} mm` : `${(mm / 1000).toFixed(2)} m`;
};

// handlers: onSelect(id or null), onDelay(id, ms), onFollow(on), onMode(mode), onReset().
// colorOf(ms) is the CSS colour of a cone that old.
export function claimWords(claimCheck) {
  return claimCheck === "golf_displacement"
    ? { failed: "certificate failed", passed: "certified", title: "cap certificate failed",
        note: "Failed link displacement certificates do not prove geometry escaped." }
    : { failed: "outside", passed: "inside", title: "cap violations",
        note: "Link checks outside the robot-clock cap cone, not incidents." };
}

export function createUi(handlers, colorOf) {
  let scene = { robots: [], cells: [] };
  let selected = null;
  let buttons = new Map();
  let rows = new Map();
  let sliderMovedAt = -Infinity;
  let failureSignature = "";
  const announced = new Set();
  const commanded = new Map();
  const slider = el("delay");
  const intro = el("intro");
  const introKey = "fore-viewer-intro-v1";
  try { if (localStorage.getItem(introKey) !== "seen") intro.showModal(); }
  catch { intro.showModal(); }
  intro.addEventListener("close", () => {
    try { localStorage.setItem(introKey, "seen"); } catch { /* Storage may be disabled. */ }
  });
  el("show-intro").addEventListener("click", () => intro.showModal());

  const cellName = (id) => scene.cells.find((cell) => cell.id === id)?.name ?? `cell ${id}`;
  const robotName = (id) => scene.robots.find((robot) => robot.id === id)?.name ?? `robot ${id}`;

  function listButton(key, name, id) {
    const button = make("button");
    button.type = "button";
    button.setAttribute("aria-pressed", "false");
    button.append(make("span", "key", key), make("span", "name", name), make("span", "where"));
    button.addEventListener("click", () => handlers.onSelect(id));
    buttons.set(id, button);
    return button;
  }

  function showDelay(value) {
    write(slider, String(value), "value");
    write(el("delay-value"), `${value} ms`);
  }

  slider.addEventListener("input", () => {
    if (selected === null) return;
    const value = Number(slider.value);
    sliderMovedAt = performance.now();
    commanded.set(selected, value);
    write(el("delay-value"), `${value} ms`);
    handlers.onDelay(selected, value);
  });
  el("follow").addEventListener("change", (event) => handlers.onFollow(event.target.checked));
  el("geometry-mode").addEventListener("change", (event) => handlers.onMode(event.target.value));
  el("reset-view").addEventListener("click", () => handlers.onReset());
  window.addEventListener("keydown", (event) => {
    if (intro.open || event.target instanceof HTMLSelectElement || event.target instanceof HTMLInputElement || event.ctrlKey || event.metaKey || event.altKey) return;
    if (event.key.toLowerCase() === "v") {
      const mode = el("geometry-mode");
      mode.selectedIndex = (mode.selectedIndex + 1) % mode.options.length;
      handlers.onMode(mode.value);
    }
    if (event.key === "Escape" || event.key === "0") handlers.onSelect(null);
    const robot = /^[1-9]$/.test(event.key) && scene.robots[Number(event.key) - 1];
    if (robot) handlers.onSelect(robot.id);
  });

  function neighborRows() {
    const body = el("neighbor-rows");
    body.replaceChildren();
    rows = new Map();
    for (const robot of scene.robots) {
      if (robot.id === selected) continue;
      const row = make("tr");
      const name = make("td");
      const chip = make("span", "chip");
      name.append(chip, robot.name);
      const cells = ["age", "ping", "injected", "gap", "state"].map((key) => make("td", key));
      row.append(name, ...cells);
      body.append(row);
      rows.set(robot.id, { row, chip, cells, heard: undefined, event: "", until: 0 });
    }
  }

  function updateNeighbors(frame) {
    const view = frame.viewsByViewer.get(selected);
    let reported = null;
    for (const [id, record] of rows) {
      const { row, chip, cells } = record;
      const held = view?.neighbors.find((neighbor) => neighbor.id === id);
      const [age, ping, injected, gap, state] = cells;
      const known = held !== undefined && held.bounded && held.capsules.length > 0;
      write(row, known ? "" : "fog", "className");
      write(age, held && Object.hasOwn(held, "envelope_age_ms")
        ? "Peak age over the frame interval" : "Instantaneous age at the recorded sample", "title");
      const ageKind = held && Object.hasOwn(held, "envelope_age_ms") ? "peak" : "instant";
      write(age, known ? `${coneAge(held).toFixed(0)} ${ageKind}` : "–");
      write(ping, held?.delay_ms != null ? held.delay_ms.toFixed(1) : "–");
      write(injected, held ? held.injected_ms.toFixed(0) : "–");
      const overlap = known && held.gap_mm !== null && held.gap_mm < 0;
      write(gap, known && held.gap_mm !== null ? length(held.gap_mm) : "–");
      write(gap, overlap ? "gap warn" : "gap", "className");
      write(gap, overlap ? "This neighbor's instantaneous cone reaches this robot" : "", "title");
      const word = held?.bounded && !known ? "state missing" : !known ? "fog" : coneAge(held) >= STALE_MS ? "stale" : "fresh";
      // Missing views indicate an observation gap, not a departure.
      if (view) {
        const present = held !== undefined;
        if (record.heard !== undefined && record.heard !== present) {
          record.event = present ? "joined" : "left";
          record.until = frame.t + 2;
        }
        record.heard = present;
      }
      write(state, frame.t < record.until ? `${record.event} · ${word}` : word);
      write(state, `state ${word}`, "className");
      write(state, known ? "" : held?.bounded ? "State not heard by the bridge" : held ? "A state is held, with no bound on its age" : "Nothing heard from it", "title");
      write(chip.style, known ? colorOf(coneAge(held)) : "", "background");
      if (held) reported = Math.max(reported ?? 0, held.injected_ms);
    }
    // The robot's own report wins once the slider has been left alone.
    if (reported !== null && performance.now() - sliderMovedAt > SLIDER_SETTLE_MS) {
      showDelay(Math.round(reported));
    }
  }

  function updateClaim(frame) {
    const { metrics, violations } = frame;
    const words = claimWords(scene.claim_check);
    write(el("violations"), count.format(metrics.violations));
    write(el("checked"), count.format(metrics.checked));
    write(el("margin"), metrics.worst_margin_mm == null ? "–" : length(metrics.worst_margin_mm));
    write(el("unchecked"), count.format(metrics.unchecked));
    write(el("cap-bounds"), `${count.format(metrics.cap_passed)} ${words.passed} · ${count.format(metrics.cap_uncertain)} uncertain`);
    write(el("belief"), `${count.format(metrics.belief_violations)} ${words.failed} · ${count.format(metrics.belief_uncertain)} uncertain · ${count.format(metrics.belief_passed)} ${words.passed}`);
    const fresh = violations.filter(v => !announced.has(`${v.viewer}/${v.robot}/${v.link}`));
    for (const v of fresh) announced.add(`${v.viewer}/${v.robot}/${v.link}`);
    if (fresh.length) write(el("announcements"), fresh.map(v => `${robotName(v.robot)} ${v.link}: cap failure in ${robotName(v.viewer)}'s view`).join(". "));
    const broken = metrics.violations > 0;
    el("claim").classList.toggle("broken", broken);
    el("failures").hidden = !broken;
    const signature = violations.map((v) => `${v.viewer}/${v.robot}/${v.link}/${v.count}/${v.worst_mm}`).join();
    if (signature === failureSignature) return;
    failureSignature = signature;
    el("failure-rows").replaceChildren(...violations.slice(0, 4).map((violation) => {
      const row = make("tr");
      row.append(
        make("td", "", `${robotName(violation.robot)} ${violation.link}`),
        make("td", "", robotName(violation.viewer)),
        make("td", "", count.format(violation.count)),
        make("td", "", length(violation.worst_mm)),
      );
      return row;
    }));
  }

  return {
    // The link to the bridge: `state` styles the page, `text` says it.
    setLink(state, text) {
      write(document.documentElement.dataset, state, "state");
      write(el("link-text"), text);
    },

    // The message over the scene, or none: { title, lines: [], commands: [] }.
    setNotice(notice) {
      const box = el("notice");
      const signature = JSON.stringify(notice);
      if (box.dataset.signature === signature) return;
      box.dataset.signature = signature;
      box.hidden = notice === null;
      if (notice === null) return;
      box.replaceChildren(
        make("h2", "", notice.title),
        ...(notice.lines ?? []).map((line) => make("p", "", line)),
        ...(notice.commands ?? []).map((command) => make("pre", "", command)),
        ...(notice.after ?? []).map((line) => make("p", "", line)),
      );
    },

    // Rebuilds what depends on the bridge's hello.
    setScene(hello) {
      scene = hello;
      const words = claimWords(hello.claim_check);
      write(el("claim-title"), words.title);
      write(el("claim-note"), `${words.note} Only states appearing in a view are checked; states held between views can be missed.`);
      write(el("intro-check"), hello.recorded
        ? (hello.claim_check === "golf_displacement"
          ? "This replay shows golf displacement checks from the recorded run."
          : "This replay shows legacy capsule checks from the recorded run.")
        : "Golf checks certified link displacement as ground truth arrives.");
      announced.clear();
      buttons = new Map();
      const list = el("robot-list");
      list.replaceChildren(listButton("0", "Ground truth", null));
      hello.robots.forEach((robot, at) => {
        list.append(listButton(at < 9 ? String(at + 1) : "", robot.name, robot.id));
      });
      slider.max = String(hello.max_delay_ms ?? 200);
      el("claim").querySelector(".fault")?.remove();
      if (hello.fault != null) {
        el("claim-details").after(make("p", "fault",
          `Fault injected: ${robotName(hello.fault)} is being driven past its speed cap, to show the check can fail.`));
      }
      commanded.clear();
      this.select(selected !== null && hello.robots.some((robot) => robot.id === selected) ? selected : null);
    },

    select(id) {
      selected = id;
      for (const [robot, button] of buttons) button.setAttribute("aria-pressed", String(robot === id));
      el("view").hidden = id === null;
      if (id === null) return;
      write(el("view-title"), `${robotName(id)}'s view`);
      sliderMovedAt = -Infinity;
      showDelay(commanded.get(id) ?? 0);
      neighborRows();
    },

    // Shows `value` on the slider as if the user had set it. For the page's `delay` parameter.
    presetDelay(id, value) {
      commanded.set(id, value);
      sliderMovedAt = performance.now();
      if (id === selected) showDelay(value);
    },

    // The slow readouts: called a few times a second, not every frame.
    update(frame) {
      updateClaim(frame);
      for (const robot of scene.robots) {
        const truth = frame.truthById.get(robot.id);
        const where = buttons.get(robot.id)?.lastChild;
        if (!where) continue;
        const status = truth ? truth.status : "offline";
        write(where, status === "live" ? (truth.members ?? []).map(cellName).join(" + ") || "between cells" : status);
        write(where, `where ${status}`, "className");
      }
      if (selected !== null) updateNeighbors(frame);
      write(el("stats"), `${frame.t.toFixed(1)} s · ${count.format(frame.metrics.messages_per_s)} msg/s`);
    },
  };
}

// Name tags that follow the robots: plain elements moved over the canvas.
export class Labels {
  constructor() {
    this.box = el("labels");
    this.tags = new Map();
  }

  reset(robots) {
    this.box.replaceChildren();
    this.tags.clear();
    for (const robot of robots) {
      const tag = make("div");
      tag.hidden = true;
      this.box.append(tag);
      this.tags.set(robot.id, tag);
    }
  }

  // Shows robot `id`'s tag centred at a point on the page, in pixels, or hides it with `x` null.
  place(id, x, y, text, className) {
    const tag = this.tags.get(id);
    if (!tag) return;
    write(tag, x === null, "hidden");
    if (x === null) return;
    write(tag, text);
    write(tag, className, "className");
    // Whole pixels keep the text sharp, and a robot standing still costs nothing.
    x = Math.round(x);
    y = Math.round(y);
    if (tag.at?.[0] === x && tag.at[1] === y) return;
    tag.at = [x, y];
    tag.style.transform = `translate(${x}px, ${y}px) translate(-50%, -100%)`;
  }
}
