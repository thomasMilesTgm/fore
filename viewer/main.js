import * as THREE from "three";
import { OrbitControls } from "three/examples/jsm/controls/OrbitControls.js";
import URDFLoader from "urdf-loader";
import { mockStream } from "./mock.js";

// Robot models, fetched by scripts/fetch-models. Colours are the viewer's own.
const MODELS = {
  rebot_arm: { urdf: "models/rebot_arm/urdf/ReBot_Arm_DM.urdf", color: 0xc9d2cc },
  rpo: { urdf: "models/rpo/urdf/rpo.urdf", color: 0xe9e4d8 },
};
const CELLS = [
  { name: "CELL A", x: -1.3, y: 0, w: 1.9, d: 1.5 },
  { name: "CELL B", x: 1.3, y: 0, w: 1.9, d: 1.5 },
];

const el = (id) => document.getElementById(id);
const canvas = el("scene");
const renderer = new THREE.WebGLRenderer({ canvas, antialias: true });
renderer.setPixelRatio(Math.min(window.devicePixelRatio, 2));
renderer.shadowMap.enabled = true;
renderer.shadowMap.type = THREE.PCFSoftShadowMap;

const scene = new THREE.Scene();
scene.background = new THREE.Color(0x0f1512);
scene.fog = new THREE.Fog(0x0f1512, 9, 22);

const camera = new THREE.PerspectiveCamera(42, 1, 0.05, 100);
camera.position.set(0, 2.5, 5.2);
const controls = new OrbitControls(camera, canvas);
controls.target.set(0, 0.3, 0.1);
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
const grid = new THREE.GridHelper(40, 80, 0x3a4a41, 0x26332c);
grid.position.y = 0.001;
scene.add(grid);

// The data is Z up (robotics convention); three.js is Y up. Everything from the stream goes in here.
const world = new THREE.Group();
world.rotation.x = -Math.PI / 2;
scene.add(world);

function label(text) {
  const c = document.createElement("canvas");
  c.width = 512; c.height = 96;
  const g = c.getContext("2d");
  g.font = "600 56px 'IBM Plex Sans Condensed', 'Arial Narrow', sans-serif";
  g.fillStyle = "#6fcf9b";
  g.textBaseline = "middle";
  g.fillText(text, 8, 48);
  const mesh = new THREE.Mesh(
    new THREE.PlaneGeometry(1.2, 0.225),
    new THREE.MeshBasicMaterial({ map: new THREE.CanvasTexture(c), transparent: true, depthWrite: false }),
  );
  return mesh;
}

for (const cell of CELLS) {
  const hw = cell.w / 2, hd = cell.d / 2;
  const outline = new THREE.LineLoop(
    new THREE.BufferGeometry().setFromPoints([
      new THREE.Vector3(-hw, -hd, 0), new THREE.Vector3(hw, -hd, 0),
      new THREE.Vector3(hw, hd, 0), new THREE.Vector3(-hw, hd, 0),
    ]),
    new THREE.LineBasicMaterial({ color: 0x6fcf9b, transparent: true, opacity: 0.55 }),
  );
  outline.position.set(cell.x, cell.y, 0.003);
  world.add(outline);
  const name = label(cell.name);
  name.position.set(cell.x - hw + 0.62, cell.y - hd - 0.16, 0.004);
  world.add(name);
}

function loadModel(key) {
  const { urdf, color } = MODELS[key];
  return new Promise((resolve, reject) => {
    const manager = new THREE.LoadingManager();
    const loader = new URDFLoader(manager);
    let robot;
    manager.onLoad = () => {
      const material = new THREE.MeshStandardMaterial({ color, roughness: 0.55, metalness: 0.15 });
      robot.traverse((o) => {
        if (o.isMesh) { o.material = material; o.castShadow = true; o.receiveShadow = true; }
      });
      // Stand the model on the floor: its base frame is not at ground level.
      robot.updateMatrixWorld(true);
      const lowest = new THREE.Box3().setFromObject(robot).min.z;
      resolve({ robot, lift: -lowest });
    };
    manager.onError = (url) => reject(new Error(`could not load ${url}`));
    loader.load(urdf, (r) => { robot = r; }, undefined, () => reject(new Error(`could not load ${urdf}`)));
  });
}

const templates = {};
const instances = new Map();

function instance(spec) {
  let inst = instances.get(spec.id);
  if (!inst) {
    const t = templates[spec.model];
    if (!t) return null;
    inst = { robot: t.robot.clone(), lift: t.lift };
    world.add(inst.robot);
    instances.set(spec.id, inst);
  }
  return inst;
}

function apply(frame) {
  for (const spec of frame.robots) {
    const inst = instance(spec);
    if (!inst) continue;
    inst.robot.position.set(spec.pose.x, spec.pose.y, inst.lift);
    inst.robot.rotation.z = spec.pose.yaw;
    for (const [name, value] of Object.entries(spec.joints)) inst.robot.setJointValue(name, value);
  }
  el("clock").textContent = `${frame.t.toFixed(1)} s`;
  el("count").textContent = String(frame.robots.length);
}

function resize() {
  const w = window.innerWidth, h = window.innerHeight;
  renderer.setSize(w, h, false);
  camera.aspect = w / h;
  camera.updateProjectionMatrix();
}
window.addEventListener("resize", resize);
resize();

renderer.setAnimationLoop(() => {
  controls.update();
  renderer.render(scene, camera);
});

try {
  for (const key of Object.keys(MODELS)) templates[key] = await loadModel(key);
  el("notice").hidden = true;
  el("source").textContent = "mock data";
  el("source").classList.add("mock");
  mockStream(apply);
  window.foreReady = true;
} catch (error) {
  el("notice").innerHTML =
    `Robot models are missing (${error.message}).<br>Run <code>scripts/fetch-models</code> from the repository root, then reload.`;
}
