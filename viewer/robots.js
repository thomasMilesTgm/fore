// The robots as their real meshes, posed from ground truth.

import * as THREE from "three";
import { capsuleRobot } from "./capsule-robot.js";
import { parseRobot, poseRobot } from "./urdf.js";
import { golfMesh, expectMeshes } from "./golf-mesh.js";
import { modelSource } from "./model-sources.js";

// Models come from local models/ or their pinned upstream sources. Colours and the rough
// sizes used for picking and labels are the viewer's own.
const MODELS = {
  rebot_arm: { color: 0xc9d2cc, height: 0.72, girth: 0.3 },
  rpo: { color: 0xe9e4d8, height: 1.32, girth: 0.3 },
};

// How a robot is drawn. `solid` is ground truth; `self` is the robot whose view is shown;
// `ghost` is the truth inside a cone; `faint` is the truth inside fog.
const LOOKS = {
  solid: { opacity: 1, emissive: 0x000000, shadow: true },
  self: { opacity: 1, emissive: 0x143524, shadow: true },
  ghost: { opacity: 0.5, emissive: 0x000000, shadow: false },
  faint: { opacity: 0.16, emissive: 0x000000, shadow: false },
};
const STALE_COLOR = 0x6d7772;

export class ModelsMissing extends Error {}

async function loadModel(source) {
  const { url: urdf, text } = source;
  return new Promise((resolve, reject) => {
    const manager = new THREE.LoadingManager();
    const failed = url => reject(new ModelsMissing(`Mesh unavailable: ${url}`));
    let robot;
    // urdf-loader reports a failed fetch and then still finishes loading, with no robot.
    manager.onLoad = () => (robot ? resolve(robot) : failed());
    manager.onError = failed;
    const loadMesh = (url, manager, done) => {
      manager.itemStart(url);
      golfMesh(url).then(geometry => done(new THREE.Mesh(geometry)), error => {
        reject(new ModelsMissing(error.message, { cause: error }));
        done(null, error); manager.itemError(url);
      }).finally(() => manager.itemEnd(url));
    };
    manager.itemStart(urdf);
    try { robot = parseRobot(text, urdf, manager, loadMesh); }
    catch (error) { reject(error); }
    manager.itemEnd(urdf);
  });
}

// Loads the models named, skipping with one warning any the viewer has no meshes for.
export async function loadModels(names, onReady = () => {}, onFailure = () => {}) {
  const templates = new Map();
  const sources = await Promise.allSettled(names.map(name => modelSource(name)));
  for (const source of sources) {
    if (source.status !== 'fulfilled') continue;
    const { text, url } = source.value;
    const xml = new DOMParser().parseFromString(text, 'text/xml');
    expectMeshes([...xml.querySelectorAll('visual geometry mesh')]
      .map(mesh => new URL(mesh.getAttribute('filename'), url).href));
  }
  for (const [index, name] of names.entries()) {
    if (!MODELS[name]) {
      onFailure(name, new ModelsMissing("Unknown model"));
      console.warn(`fore viewer: no meshes for model "${name}"; using published capsules`);
      continue;
    }
    try {
      if (sources[index].status === 'rejected') throw sources[index].reason;
      const template = await loadModel(sources[index].value);
      templates.set(name, template);
      onReady(name, template);
    }
    catch (error) { onFailure(name, error); console.warn(`fore viewer: ${name} meshes unavailable; using published capsules`, error); }
  }
  return templates;
}

const lerp = (a, b, t) => a + (b - a) * t;
// From angle `a` to angle `b` the short way round.
const lerpAngle = (a, b, t) => a + Math.atan2(Math.sin(b - a), Math.cos(b - a)) * t;

export class Robots {
  constructor(world) {
    this.world = world;
    this.list = [];
    this.byId = new Map();
    this.pickables = [];
    this.mode = "meshes";
  }

  // Replaces every robot with those of a hello: [{ id, name, model, cell }].
  reset(robots, templates) {
    for (const robot of this.list) {
      this.world.remove(robot.root, robot.published, robot.handle, robot.shadowProxy);
      robot.shadowProxy.geometry.dispose();
      robot.shadowProxy.material.dispose();
      for (const material of robot.materials) material.dispose();
    }
    this.list = [];
    this.byId.clear();
    for (const info of robots) {
      const template = templates.get(info.model);
      const { color, height, girth } = MODELS[info.model] ?? MODELS.rebot_arm;
      const material = new THREE.MeshStandardMaterial({ color, roughness: 0.55, metalness: 0.15, side: THREE.DoubleSide });
      const root = template ? template.clone() : capsuleRobot(material);
      const materials = [material];
      root.traverse((o) => {
        if (!o.isMesh) return;
        if (template) {
          const source = o.material;
          const hasMaterial = o.parent?.urdfNode?.querySelector("material");
          o.material = new THREE.MeshStandardMaterial({ color: hasMaterial ? source.color : color,
            roughness: 0.48, metalness: 0.18, side: THREE.DoubleSide });
          o.material.userData.baseColor = o.material.color.getHex();
          o.material.userData.baseOpacity = source.opacity;
          materials.push(o.material);
        } else o.material = material;
        // Avoid self-shadow acne on thin imported sheets; keep their floor contact shadows.
        o.castShadow = Boolean(template); o.receiveShadow = false;
      });
      // The display shows what the bridge checked, so nothing here clamps a joint.
      for (const name in root.joints) root.joints[name].ignoreLimits = true;
      root.visible = false;
      const published = template ? capsuleRobot(material) : root;
      published.visible = false;
      if (published !== root) this.world.add(published);
      // An unseen cylinder around the robot: what a click or the pointer is tested against.
      const handle = new THREE.Mesh(
        new THREE.CylinderGeometry(girth, girth, height, 12),
        new THREE.MeshBasicMaterial({ visible: false }),
      );
      handle.rotation.x = Math.PI / 2;
      handle.userData.id = info.id;
      const shadowProxy = new THREE.Mesh(
        new THREE.CapsuleGeometry(girth / 2, Math.max(0, height - girth), 4, 8),
        new THREE.MeshBasicMaterial({ colorWrite: false, depthWrite: false }),
      );
      shadowProxy.rotation.x = Math.PI / 2;
      shadowProxy.castShadow = true;
      shadowProxy.visible = false;
      this.world.add(root, handle, shadowProxy);
      const robot = {
        capsuleOnly: !template, id: info.id, name: info.name, model: info.model, color, height, root, published, handle, shadowProxy, material, materials,
        look: "solid", stale: false, heard: false, cell: info.cell,
        // Where it stands now, in the data's frame.
        x: 0, y: 0,
      };
      this.list.push(robot);
      this.byId.set(info.id, robot);
    }
    this.pickables = this.list.map((robot) => robot.handle);
  }

  // Poses every robot between two frames' ground truth: `t` is 0 at `from` and 1 at `to`.
  pose(from, to, t) {
    for (const robot of this.list) {
      const b = to.truthById.get(robot.id);
      const a = from.truthById.get(robot.id) ?? b;
      robot.heard = b !== undefined;
      robot.root.visible = robot.heard && (robot.capsuleOnly || this.mode !== "capsules");
      if (!robot.capsuleOnly) robot.published.visible = robot.heard && this.mode === "capsules";
      robot.shadowProxy.visible = robot.heard && (robot.capsuleOnly || this.mode === "capsules");
      if (!b) continue;
      robot.x = lerp(a.pose.x, b.pose.x, t);
      robot.y = lerp(a.pose.y, b.pose.y, t);
      if (robot.capsuleOnly || this.mode === "capsules") {
        const current = to.twinsById.get(robot.id)?.capsules ?? [];
        const previous = from.twinsById.get(robot.id)?.capsules ?? [];
        robot.published.updateCapsules(current.map((c, i) => {
          const before = previous.length === current.length ? previous[i] : c;
          return { a: c.a.map((v, j) => lerp(before.a[j], v, t)),
            b: c.b.map((v, j) => lerp(before.b[j], v, t)), radius: lerp(before.radius, c.radius, t) };
        }));
      }
      if (!robot.capsuleOnly) {
        const joints = Object.fromEntries(Object.entries(b.joints).map(([name, value]) =>
          [name, a.joints[name] === undefined ? value : lerp(a.joints[name], value, t)]));
        poseRobot(robot.root, { x: robot.x, y: robot.y, z: lerp(a.pose.z, b.pose.z, t),
          yaw: lerpAngle(a.pose.yaw, b.pose.yaw, t) }, joints);
      }
      robot.handle.position.set(robot.x, robot.y, robot.height / 2);
      robot.shadowProxy.position.copy(robot.handle.position);
      robot.cell = b.cell;
      if (robot.displayMode !== this.mode) robot.dressed = false;
      robot.displayMode = this.mode;
      this.dress(robot, robot.look, b.status === "stale");
    }
  }

  snapshot(frame) {
    const truthById = new Map(frame.truthById);
    for (const robot of this.list) {
      const truth = truthById.get(robot.id);
      if (!truth || !robot.heard || robot.capsuleOnly) continue;
      truthById.set(robot.id, { ...truth,
        pose: { x: robot.x, y: robot.y, z: robot.root.position.z, yaw: robot.root.rotation.z },
        joints: Object.fromEntries(Object.keys(truth.joints).map(name => [name, robot.root.joints[name].jointValue[0]])),
      });
    }
    return { ...frame, truthById };
  }

  // Sets how a robot is drawn. Materials are only touched when something changes.
  dress(robot, look, stale = robot.stale) {
    if (robot.look === look && robot.stale === stale && robot.dressed) return;
    const { opacity, emissive, shadow } = LOOKS[look];
    for (const material of robot.materials) {
      material.color.setHex(stale ? STALE_COLOR : (material.userData.baseColor ?? robot.color));
      material.emissive.setHex(emissive);
      material.opacity = opacity * (material.userData.baseOpacity ?? 1);
      material.transparent = material.opacity < 1;
      material.needsUpdate = true;
    }
    if (robot.shadow !== shadow) {
      robot.shadowProxy.castShadow = shadow;
      robot.shadow = shadow;
    }
    // Drawn before the cones, so that a cone blends over the robot inside it.
    for (const root of new Set([robot.root, robot.published])) {
      root.traverse((o) => {
        if (!o.isMesh) return;
        o.renderOrder = opacity < 1 ? 1 : 0;
        o.castShadow = shadow && !robot.capsuleOnly && root === robot.root;
      });
    }
    Object.assign(robot, { look, stale, dressed: true });
  }

  // The id of the robot under a ray, or null.
  pick(raycaster) {
    for (const hit of raycaster.intersectObjects(this.pickables, false)) {
      const id = hit.object.userData.id;
      if (this.byId.get(id).heard) return id;
    }
    return null;
  }
}
