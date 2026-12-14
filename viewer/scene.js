// The stage: renderer, camera, lights, floor and cell outlines.

import * as THREE from "three";
import { cinema } from "./runtime.js";

const FLOOR = 0x0f1512;
const ACCENT = 0x6fcf9b;
// The default view takes in both cells and the aisle the humanoid walks.
const HOME = { position: [0, 2.8, 5.0], target: [0, 0.55, 0.1] };
// How quickly the camera closes on a robot it follows, per second.
const FOLLOW_RATE = 4;
// Side-on, with +X (the flight) running left to right. Values use the legacy Y-up camera input.
const GOLF_HOME = { position: [8.25, 7, 20], target: [8.25, 1.2, 0] };
const JOBS_HOME = { position: [0, 3.8, 7.5], target: [0, 0.8, 0.1] };

export function createStage() {
  cinema.on("error", error => console.error("fore viewer: Cinema render failed", error));
  const { renderer, scene } = cinema.three;
  renderer.setPixelRatio(Math.min(window.devicePixelRatio, 2));
  renderer.toneMapping = THREE.ACESFilmicToneMapping;
  renderer.toneMappingExposure = 1.0;
  renderer.shadowMap.enabled = true;
  renderer.shadowMap.type = THREE.PCFSoftShadowMap;
  scene.fog = new THREE.Fog(FLOOR, 10000, 24000);
  // Cinema fits clip planes to CAD models. Our interop floor and robots are outside those bounds.
  // Set the bridge's stage range before Three.js projects it, retaining floor-label precision.
  scene.onBeforeRender = (_renderer, _scene, camera) => {
    camera.near = 50;
    camera.far = 100000;
    camera.updateProjectionMatrix();
  };
  // Cinema owns rendering and navigation. Interop retains the floor, shadows and custom shells.
  for (const child of [...scene.children]) if (child.isLight) scene.remove(child);
  const ambient = new THREE.HemisphereLight(0xdfeee4, 0x293d48, 1.2);
  ambient.position.set(0, 0, 1);
  scene.add(ambient);
  const sun = new THREE.DirectionalLight(0xffffff, 2.2);
  sun.position.set(3000, -4000, 6000);
  sun.castShadow = true;
  sun.shadow.mapSize.set(2048, 2048);
  Object.assign(sun.shadow.camera, { left: -5000, right: 5000, top: 4000, bottom: -4000, near: 500, far: 20000 });
  sun.shadow.bias = -0.00015;
  sun.shadow.normalBias = 15;
  scene.add(sun);
  const fill = new THREE.DirectionalLight(0xddeaff, 0.8);
  fill.position.set(-4000, 2000, 3000);
  scene.add(fill);

  const floor = new THREE.Mesh(
    new THREE.PlaneGeometry(40000, 40000),
    new THREE.MeshStandardMaterial({ color: 0x151d19, roughness: 0.95 }),
  );

  floor.receiveShadow = true;
  scene.add(floor);
  const grid = new THREE.GridHelper(40000, 80, 0x34433a, 0x222d27);
  grid.rotation.x = Math.PI / 2;
  grid.position.z = 1;
  scene.add(grid);

  // Bridge interop uses metres; Cinema and golf share a Z-up millimetre stage.
  const world = new THREE.Group();
  world.scale.setScalar(1000);
  scene.add(world);

  // All vertices come from golf's tessellation in the hello, even without WASM.
  const cargo = new THREE.Group();
  cargo.visible = false;
  world.add(cargo);
  function clearMeshes(group) {
    for (const mesh of [...group.children]) {
      mesh.geometry.dispose(); mesh.material.dispose(); group.remove(mesh);
    }
  }
  function environmentMesh(fixture) {
    const geometry = new THREE.BufferGeometry();
    geometry.setAttribute("position", new THREE.Float32BufferAttribute(fixture.points.flat(), 3));
    geometry.setIndex(fixture.triangles.flat());
    geometry.computeVertexNormals();
    const color = fixture.name === "parcel" ? 0xf5ba55
      : fixture.name === "collection tray" ? 0x758b91 : 0x394c46;
    const mesh = new THREE.Mesh(geometry, new THREE.MeshStandardMaterial({ color, roughness: 0.85, flatShading: true }));
    mesh.name = fixture.name;
    mesh.receiveShadow = true; mesh.castShadow = true;
    return mesh;
  }

  const fixtures = new THREE.Group();
  world.add(fixtures);
  const cells = new THREE.Group();
  world.add(cells);
  const outlines = new Map();

  // The stage itself occupies the space between the panels.
  cinema.camera.filmOffset = 0;

  const millimetres = v => [v[0] * 1000, -v[2] * 1000, v[1] * 1000];
  const arc = new THREE.Line(new THREE.BufferGeometry(), new THREE.LineBasicMaterial({ color: 0xf3d36b, transparent: true, opacity: 0.35 }));
  world.add(arc);
  const trail = new THREE.Line(new THREE.BufferGeometry(),
    new THREE.LineBasicMaterial({ color: 0xffff55, fog: false }));
  trail.name = "ball-trail";
  world.add(trail);
  let home = HOME;
  function resetView(view = home) {
    cinema.camera.set({ projection: "perspective", fov: 40, up: [0, 0, 1],
      position: millimetres(view === home ? (() => {
        const rect = document.getElementById('scene').getBoundingClientRect();
        const scale = Math.max(1, 1.35 / (rect.width / rect.height));
        return view.position.map((x, i) => view.target[i] + (x - view.target[i]) * scale);
      })() : view.position), target: millimetres(view.target) });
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
    cinema, renderer, scene, get camera() { return cinema.three.camera; }, world, resetView,

    // Cargo is display-only and is deliberately absent from robot cones.
    setBox(before, after, t) {
      cargo.visible = Boolean(after);
      if (!after) return;
      const a = before?.position ?? after.position;
      cargo.position.set(...after.position.map((value, i) => a[i] + (value - a[i]) * t));
    },

    // Install the golf meshes supplied by this recording or live hello.
    setAdvisoryArc(points) {
      arc.visible = Boolean(points?.length);
      if (arc.visible) {
        arc.geometry.dispose();
        arc.geometry = new THREE.BufferGeometry().setFromPoints(points.map(p => new THREE.Vector3(...p)));
      }
    },
    setBallTrail(points) {
      trail.visible = points.length > 1;
      trail.geometry.dispose();
      trail.geometry = new THREE.BufferGeometry().setFromPoints(points.map(p => new THREE.Vector3(...p)));
    },
    setFixtures(list) {
      home = list.length ? JOBS_HOME : HOME;
      clearMeshes(fixtures);
      clearMeshes(cargo);
      for (const fixture of list) {
        (fixture.name === "parcel" ? cargo : fixtures).add(environmentMesh(fixture));
      }
    },
    async setCells(list) {
      const fore = list.some(cell => cell.name === "FORE");
      floor.position.x = grid.position.x = fore ? 10000 : 0;
      if (fore) home = GOLF_HOME;
      scene.fog.near = fore ? 35000 : 10000;
      scene.fog.far = fore ? 65000 : 24000;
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
        name.position.set(cell.x, cell.y - hd + 0.16, 0.004);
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
      offset.copy(goal).sub(cinema.camera.target).multiplyScalar(Math.min(1, FOLLOW_RATE * dt));
      const position = new THREE.Vector3().copy(cinema.camera.position).add(offset);
      const target = new THREE.Vector3().copy(cinema.camera.target).add(offset);
      cinema.camera.set({ position: position.toArray(), target: target.toArray() });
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
