// The stage: renderer, camera, lights, floor and cell outlines.

import * as THREE from "three";
import { OrbitControls } from "three/examples/jsm/controls/OrbitControls.js";

const FLOOR = 0x0f1512;
const ACCENT = 0x6fcf9b;
// The default view takes in both cells and the aisle the humanoid walks.
const HOME = { position: [0, 5.4, 8.0], target: [0, 0.45, 0.1] };
// How quickly the camera closes on a robot it follows, per second.
const FOLLOW_RATE = 4;

export function createStage(canvas) {
  const renderer = new THREE.WebGLRenderer({ canvas, antialias: true });
  renderer.setPixelRatio(Math.min(window.devicePixelRatio, 2));
  renderer.shadowMap.enabled = true;
  renderer.shadowMap.type = THREE.PCFSoftShadowMap;

  const scene = new THREE.Scene();
  scene.background = new THREE.Color(FLOOR);
  scene.fog = new THREE.Fog(FLOOR, 10, 24);

  const camera = new THREE.PerspectiveCamera(40, 1, 0.05, 100);
  const controls = new OrbitControls(camera, canvas);
  controls.enableDamping = true;
  controls.maxPolarAngle = Math.PI / 2 - 0.02;
  controls.minDistance = 0.6;
  controls.maxDistance = 14;

  scene.add(new THREE.HemisphereLight(0xdfeee4, 0x1a221d, 0.9));
  const sun = new THREE.DirectionalLight(0xffffff, 2.2);
  sun.position.set(3, 6, 4);
  sun.castShadow = true;
  sun.shadow.mapSize.set(2048, 2048);
  Object.assign(sun.shadow.camera, { left: -5, right: 5, top: 4, bottom: -4, near: 0.5, far: 20 });
  scene.add(sun);

  const floor = new THREE.Mesh(
    new THREE.PlaneGeometry(40, 40),
    new THREE.MeshStandardMaterial({ color: 0x151d19, roughness: 0.95 }),
  );
  floor.rotation.x = -Math.PI / 2;
  floor.receiveShadow = true;
  scene.add(floor);
  const grid = new THREE.GridHelper(40, 80, 0x34433a, 0x222d27);
  grid.position.y = 0.001;
  scene.add(grid);

  // The data is Z up (the robotics convention) and three.js is Y up. Everything from the bridge
  // goes in this group.
  const world = new THREE.Group();
  world.rotation.x = -Math.PI / 2;
  scene.add(world);

  const cells = new THREE.Group();
  world.add(cells);
  const outlines = new Map();

  // The picture is centred in the space between the side panels, not in the window.
  function resize() {
    const w = window.innerWidth, h = window.innerHeight;
    const left = document.getElementById("left")?.getBoundingClientRect().right ?? 0;
    const right = w - (document.getElementById("right")?.getBoundingClientRect().left ?? w);
    renderer.setSize(w, h, false);
    camera.aspect = w / h;
    camera.setViewOffset(w, h, w > 1100 ? (right - left) / 2 : 0, 0, w, h);
    camera.updateProjectionMatrix();
  }
  window.addEventListener("resize", resize);
  resize();

  function resetView(view = HOME) {
    camera.position.fromArray(view.position);
    controls.target.fromArray(view.target);
    controls.update();
  }
  resetView();

  const offset = new THREE.Vector3();
  const goal = new THREE.Vector3();

  // A ring on the floor under the robot whose view is shown.
  const ring = new THREE.Mesh(
    new THREE.RingGeometry(0.3, 0.325, 64),
    new THREE.MeshBasicMaterial({ color: ACCENT, transparent: true, opacity: 0.9, depthWrite: false }),
  );
  ring.visible = false;
  world.add(ring);

  return {
    renderer, scene, camera, controls, world, resetView,

    // Draws the outline and name of each cell: [{ id, name, x, y, w, d }].
    async setCells(list) {
      // The names are painted to a canvas, which needs the font first. A blocked font host must
      // not stop the page.
      await document.fonts.load("600 56px 'IBM Plex Sans Condensed'").catch(() => {});
      cells.clear();
      outlines.clear();
      for (const cell of list) {
        const hw = cell.w / 2, hd = cell.d / 2;
        const material = new THREE.LineBasicMaterial({ color: ACCENT, transparent: true, opacity: 0.5 });
        const outline = new THREE.LineLoop(
          new THREE.BufferGeometry().setFromPoints([
            new THREE.Vector3(-hw, -hd, 0), new THREE.Vector3(hw, -hd, 0),
            new THREE.Vector3(hw, hd, 0), new THREE.Vector3(-hw, hd, 0),
          ]),
          material,
        );
        outline.position.set(cell.x, cell.y, 0.003);
        cells.add(outline);
        const name = nameplate(String(cell.name));
        name.position.set(cell.x - hw + 0.62, cell.y - hd - 0.17, 0.004);
        cells.add(name);
        outlines.set(cell.id, [material, name.material]);
      }
    },

    // Puts the ring at a point of the floor, in the data's frame, or hides it with `x` null.
    mark(x, y) {
      ring.visible = x !== null;
      if (x !== null) ring.position.set(x, y, 0.005);
    },

    // Lights the cells in `lit` (a Set of ids) and dims the rest. With `lit` null all are equal.
    lightCells(lit) {
      for (const [id, materials] of outlines) {
        const opacity = lit === null ? 0.5 : lit.has(id) ? 0.9 : 0.16;
        if (materials[0].opacity === opacity) continue;
        for (const material of materials) material.opacity = opacity;
      }
    },

    // Moves the camera with `point` (in three.js coordinates), keeping its angle and distance.
    follow(point, dt) {
      goal.copy(point);
      offset.copy(goal).sub(controls.target).multiplyScalar(Math.min(1, FOLLOW_RATE * dt));
      controls.target.add(offset);
      camera.position.add(offset);
    },
  };
}

function nameplate(text) {
  const c = document.createElement("canvas");
  c.width = 512; c.height = 96;
  const g = c.getContext("2d");
  g.font = "600 56px 'IBM Plex Sans Condensed', 'Arial Narrow', sans-serif";
  g.fillStyle = "#6fcf9b";
  g.textBaseline = "middle";
  g.fillText(text, 8, 48);
  return new THREE.Mesh(
    new THREE.PlaneGeometry(1.2, 0.225),
    new THREE.MeshBasicMaterial({ map: new THREE.CanvasTexture(c), transparent: true, opacity: 0.5, depthWrite: false }),
  );
}
