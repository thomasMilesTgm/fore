// One Cinema viewer, and its own Three.js classes for URDF and custom shader interop.
import { createViewer } from './vendor/cinema-js/cinema.js';

function start() {
  try {
    return createViewer(document.getElementById("scene"), {
      preloadKernel: false, theme: "dark", background: "#0f1512", upAxis: "y",
      viewCube: false, measure: false, ruler: false, assemblyTree: false,
      bindings: { mouseButtons: { LEFT: [{ phase: 'drag', command: { action: 'orbit' } }] },
        keys: Object.fromEntries(
        ['0', '1', '2', '3', '4', '5', '6', '7', '8', '9', 'v', 'Escape'].map(key => [key, null])) },
      selectOnClick: false, motionGizmo: false, orbitPivot: "viewCenter",
      minHeight: 0.4, maxHeight: 12, panLimit: 0, zoomOutLimit: 0, motionSmoothing: "full",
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
