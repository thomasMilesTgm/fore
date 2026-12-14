// One Cinema viewer, with its own Three.js classes for floor and frame-overlay interop.
import { createViewer } from './vendor/cinema-js/cinema.js';

function start() {
  try {
    return createViewer(document.getElementById("scene"), {
      preloadKernel: false, theme: "dark", background: "#0f1512", upAxis: "z",
      viewCube: false, measure: false, ruler: false, assemblyTree: true,
      bindings: { mouseButtons: { LEFT: [{ phase: 'drag', command: { action: 'orbit' } }] },
        keys: Object.fromEntries(
        ['0', '1', '2', '3', '4', '5', '6', '7', '8', '9', 'v', 'Escape'].map(key => [key, null])),
        // Face highlighting on hover re-picks every mesh under the pointer; the demo has no use for it.
        entries: { 'selection/hover': null } },
      selectOnClick: false, motionGizmo: false, orbitPivot: "viewCenter",
      minHeight: 400, maxHeight: 12000, panLimit: 0, zoomOutLimit: 0, motionSmoothing: "full",
    });
  } catch (error) {
    document.documentElement.dataset.state = 'failed';
    document.getElementById('notice').textContent =
      `This browser could not start the 3D viewer: ${error.message}`;
    throw error;
  }
}
export const cinema = start();
export const THREE = cinema.three.THREE;

// Keep Cinema's native tree controls beside Fore's selector, outside the drawing area.
const tree = document.querySelector('#scene .golf-assembly-tree');
const assembly = document.getElementById('assembly');
const theme = getComputedStyle(tree);
for (const key of theme) if (key.startsWith('--golf-')) {
  assembly.style.setProperty(key, theme.getPropertyValue(key));
}
assembly.append(tree);
