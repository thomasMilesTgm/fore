// Capsules and fog: what a robot holds of its neighbors.
//
// Every capsule on screen is one instance of a shared cylinder and two of a shared sphere, drawn
// in two passes. The first writes depth only; the second colours the surface left in front. So
// overlapping capsules read as one clean shell rather than as stacked layers of glass, and the
// robot drawn before them shows through.

import * as THREE from "three";

// Age to colour: green to 30 ms, amber at 80 ms, red from 150 ms. The legend says the same.
const AGE_STOPS = [
  [30, new THREE.Color(0x6fcf9b)],
  [80, new THREE.Color(0xf0b95a)],
  [150, new THREE.Color(0xef6b5e)],
];
export const TWIN_COLOR = new THREE.Color(0x6fcf9b);

// Writes the colour for a state `ms` old to `out`.
export function ageColor(ms, out) {
  if (ms <= AGE_STOPS[0][0]) return out.copy(AGE_STOPS[0][1]);
  for (let i = 1; i < AGE_STOPS.length; i++) {
    const [at, color] = AGE_STOPS[i];
    const [before, colorBefore] = AGE_STOPS[i - 1];
    if (ms <= at) return out.copy(colorBefore).lerp(color, (ms - before) / (at - before));
  }
  return out.copy(AGE_STOPS[AGE_STOPS.length - 1][1]);
}

const VERTEX = /* glsl */ `
  attribute vec4 tint;
  varying vec4 vTint;
  varying vec3 vNormal;
  varying vec3 vToEye;
  void main() {
    // A cylinder is stretched unevenly, so its normals are scaled back before they are turned.
    mat3 m = mat3(instanceMatrix);
    vec3 n = normal / vec3(dot(m[0], m[0]), dot(m[1], m[1]), dot(m[2], m[2]));
    vNormal = normalMatrix * (m * n);
    vec4 position4 = modelViewMatrix * instanceMatrix * vec4(position, 1.0);
    vToEye = -position4.xyz;
    vTint = tint;
    gl_Position = projectionMatrix * position4;
  }`;
// Clear where the surface faces the eye and stronger toward its edge, like a soap bubble: the
// robot inside stays visible and the outline stays sharp.
const FRAGMENT = /* glsl */ `
  varying vec4 vTint;
  varying vec3 vNormal;
  varying vec3 vToEye;
  void main() {
    float facing = abs(dot(normalize(vNormal), normalize(vToEye)));
    float edge = pow(1.0 - facing, 2.2);
    gl_FragColor = vec4(vTint.rgb, vTint.a * 0.12 + sqrt(vTint.a) * 0.88 * edge);
  }`;
// The same arithmetic as above, so that both passes give every pixel the same depth.
const DEPTH_VERTEX = /* glsl */ `
  void main() {
    vec4 position4 = modelViewMatrix * instanceMatrix * vec4(position, 1.0);
    gl_Position = projectionMatrix * position4;
  }`;
const DEPTH_FRAGMENT = /* glsl */ `void main() { gl_FragColor = vec4(0.0); }`;

const Y = new THREE.Vector3(0, 1, 0);

export class Capsules {
  // Room for `capacity` capsules, drawn inside `parent`.
  constructor(parent, capacity) {
    this.capacity = capacity;
    this.count = 0;
    // Marked transparent only to be drawn in order with the ghosts and the shells.
    const depth = new THREE.ShaderMaterial({
      vertexShader: DEPTH_VERTEX, fragmentShader: DEPTH_FRAGMENT, colorWrite: false,
      transparent: true,
    });
    const shell = new THREE.ShaderMaterial({
      vertexShader: VERTEX, fragmentShader: FRAGMENT,
      transparent: true, depthWrite: false, depthFunc: THREE.LessEqualDepth,
    });
    const part = (geometry, instances) => {
      const tint = new THREE.InstancedBufferAttribute(new Float32Array(4 * instances), 4);
      tint.setUsage(THREE.DynamicDrawUsage);
      geometry.setAttribute("tint", tint);
      const meshes = [depth, shell].map((material, pass) => {
        const mesh = new THREE.InstancedMesh(geometry, material, instances);
        mesh.instanceMatrix.setUsage(THREE.DynamicDrawUsage);
        mesh.frustumCulled = false;
        // After the robots drawn as ghosts (1), depth before colour.
        mesh.renderOrder = 2 + pass;
        mesh.count = 0;
        parent.add(mesh);
        return mesh;
      });
      // Both passes draw the same instances, so they share one set of matrices.
      meshes[1].instanceMatrix = meshes[0].instanceMatrix;
      return { tint, meshes, matrices: meshes[0].instanceMatrix, used: 0 };
    };
    this.tubes = part(new THREE.CylinderGeometry(1, 1, 1, 24, 1, true), capacity);
    this.balls = part(new THREE.SphereGeometry(1, 24, 14), 2 * capacity);
    this.parts = [this.tubes, this.balls];

    this.a = new THREE.Vector3();
    this.b = new THREE.Vector3();
    this.axis = new THREE.Vector3();
    this.scale = new THREE.Vector3();
    this.turn = new THREE.Quaternion();
    this.noTurn = new THREE.Quaternion();
    this.matrix = new THREE.Matrix4();
  }

  begin() {
    this.count = 0;
    this.tubes.used = 0;
    this.balls.used = 0;
  }

  // Adds the capsule a fraction `t` of the way from `from` to `to`, two capsules of the shape
  // { a, b, radius }, in `color` at `alpha`. Keep the larger radius throughout.
  add(from, to, t, color, alpha) {
    if (this.count === this.capacity) return;
    this.count++;
    const { a, b, axis, scale, turn, matrix } = this;
    a.fromArray(from.a).lerp(b.fromArray(to.a), t);
    b.fromArray(from.b).lerp(axis.fromArray(to.b), t);
    const radius = Math.max(from.radius, to.radius);
    scale.setScalar(radius);
    this.put(this.balls, matrix.compose(a, this.noTurn, scale), color, alpha);
    axis.copy(b).sub(a);
    const length = axis.length();
    // A segment with no length is a ball.
    if (length < 1e-6) return;
    this.put(this.balls, matrix.compose(b, this.noTurn, scale), color, alpha);
    turn.setFromUnitVectors(Y, axis.divideScalar(length));
    a.add(b).multiplyScalar(0.5);
    this.put(this.tubes, matrix.compose(a, turn, scale.set(radius, length, radius)), color, alpha);
  }

  put(part, matrix, color, alpha) {
    const at = part.used++;
    matrix.toArray(part.matrices.array, 16 * at);
    const tint = part.tint.array;
    tint[4 * at] = color.r;
    tint[4 * at + 1] = color.g;
    tint[4 * at + 2] = color.b;
    tint[4 * at + 3] = alpha;
  }

  end() {
    for (const part of this.parts) {
      for (const mesh of part.meshes) mesh.count = part.used;
      part.matrices.needsUpdate = true;
      part.tint.needsUpdate = true;
    }
  }
}

// Soft blobs where a robot knows nothing certain: no state heard, or no bound on its age. Each
// is a pool of mist on the floor with a haze standing over it.
export class Fog {
  constructor(parent, capacity) {
    const c = document.createElement("canvas");
    c.width = c.height = 128;
    const g = c.getContext("2d");
    const fade = g.createRadialGradient(64, 64, 2, 64, 64, 64);
    fade.addColorStop(0, "rgba(150, 168, 158, 0.5)");
    fade.addColorStop(0.5, "rgba(130, 150, 140, 0.26)");
    fade.addColorStop(1, "rgba(120, 140, 130, 0)");
    g.fillStyle = fade;
    g.fillRect(0, 0, 128, 128);
    const map = new THREE.CanvasTexture(c);
    const haze = new THREE.SpriteMaterial({ map, transparent: true, depthWrite: false });
    const pool = new THREE.MeshBasicMaterial({ map, transparent: true, depthWrite: false });
    const disc = new THREE.PlaneGeometry(1, 1);
    this.blobs = Array.from({ length: capacity }, () => {
      const blob = new THREE.Group();
      blob.add(new THREE.Sprite(haze), new THREE.Mesh(disc, pool));
      blob.children[0].renderOrder = 4;
      blob.children[1].renderOrder = 4;
      blob.visible = false;
      parent.add(blob);
      return blob;
    });
    this.used = 0;
  }

  begin() {
    this.used = 0;
  }

  // Fog over a robot `height` tall standing at a point of the floor, in the data's frame.
  add(x, y, height) {
    const blob = this.blobs[this.used];
    if (!blob) return;
    this.used++;
    blob.position.set(x, y, 0);
    const [haze, pool] = blob.children;
    // The haze stands on the floor rather than through it, a little taller than the robot.
    haze.position.z = 0.62 * height;
    haze.scale.set(1.5 + 0.3 * height, 1.24 * height, 1);
    pool.position.z = 0.006;
    pool.scale.setScalar(1.4 + 0.4 * height);
    blob.visible = true;
  }

  end() {
    for (let i = this.used; i < this.blobs.length; i++) this.blobs[i].visible = false;
  }
}
