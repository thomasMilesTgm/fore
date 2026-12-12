// The robots as their real meshes, posed from ground truth.

import * as THREE from "three";
import { capsuleRobot } from "./capsule-robot.js";
import URDFLoader from "urdf-loader";

// The models are fetched by scripts/fetch-models and served beside the page. Colours and the
// rough sizes used for picking and labels are the viewer's own.
// Single switch for attempting model fetches on hosted pages. Models are not shipped there.
const HOSTED_MESHES = false;
const MODELS = {
  rebot_arm: { urdf: "models/rebot_arm/urdf/ReBot_Arm_DM.urdf", color: 0xc9d2cc, height: 0.72, girth: 0.3 },
  rpo: { urdf: "models/rpo/urdf/rpo.urdf", color: 0xe9e4d8, height: 1.32, girth: 0.3 },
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

function loadModel(name) {
  const { urdf } = MODELS[name];
  return new Promise((resolve, reject) => {
    const manager = new THREE.LoadingManager();
    const loader = new URDFLoader(manager);
    const failed = () => reject(new ModelsMissing(urdf));
    let robot;
    // urdf-loader reports a failed fetch and then still finishes loading, with no robot.
    manager.onLoad = () => (robot ? resolve(robot) : failed());
    manager.onError = failed;
    loader.load(urdf, (loaded) => { robot = loaded; }, undefined, failed);
  });
}

// Loads the models named, skipping with one warning any the viewer has no meshes for.
export async function loadModels(names) {
  const templates = new Map();
  if (!HOSTED_MESHES && !["localhost", "127.0.0.1", "[::1]"].includes(location.hostname)) return templates;
  for (const name of names) {
    if (!MODELS[name]) {
      console.warn(`fore viewer: no meshes for model "${name}"; using published capsules`);
      continue;
    }
    try { templates.set(name, await loadModel(name)); }
    catch (error) { if (!(error instanceof ModelsMissing)) throw error; }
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
  }

  // Replaces every robot with those of a hello: [{ id, name, model, cell }].
  reset(robots, templates) {
    for (const robot of this.list) {
      this.world.remove(robot.root, robot.handle, robot.shadowProxy);
      robot.shadowProxy.geometry.dispose();
      robot.shadowProxy.material.dispose();
      robot.material.dispose();
    }
    this.list = [];
    this.byId.clear();
    for (const info of robots) {
      const template = templates.get(info.model);
      const { color, height, girth } = MODELS[info.model] ?? MODELS.rebot_arm;
      const material = new THREE.MeshStandardMaterial({ color, roughness: 0.55, metalness: 0.15 });
      const root = template ? template.clone() : capsuleRobot(material);
      root.traverse((o) => {
        if (o.isMesh) { o.material = material; o.castShadow = false; o.receiveShadow = true; }
      });
      // The display shows what the bridge checked, so nothing here clamps a joint.
      for (const name in root.joints) root.joints[name].ignoreLimits = true;
      root.visible = false;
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
        capsuleOnly: !template, id: info.id, name: info.name, model: info.model, color, height, root, handle, shadowProxy, material,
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
      robot.root.visible = robot.heard;
      robot.shadowProxy.visible = robot.heard;
      if (!b) continue;
      robot.x = lerp(a.pose.x, b.pose.x, t);
      robot.y = lerp(a.pose.y, b.pose.y, t);
      if (robot.capsuleOnly) {
        const current = to.twinsById.get(robot.id)?.capsules ?? [];
        const previous = from.twinsById.get(robot.id)?.capsules ?? [];
        robot.root.updateCapsules(current.map((c, i) => {
          const before = previous.length === current.length ? previous[i] : c;
          return { a: c.a.map((v, j) => lerp(before.a[j], v, t)),
            b: c.b.map((v, j) => lerp(before.b[j], v, t)), radius: lerp(before.radius, c.radius, t) };
        }));
      } else {
        robot.root.position.set(robot.x, robot.y, b.pose.z);
        robot.root.rotation.z = lerpAngle(a.pose.yaw, b.pose.yaw, t);
      }
      robot.handle.position.set(robot.x, robot.y, robot.height / 2);
      robot.shadowProxy.position.copy(robot.handle.position);
      for (const name of robot.capsuleOnly ? [] : Object.keys(b.joints)) {
        const before = a.joints[name];
        robot.root.setJointValue(name, before === undefined ? b.joints[name] : lerp(before, b.joints[name], t));
      }
      robot.cell = b.cell;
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
    const material = robot.material;
    material.color.setHex(stale ? STALE_COLOR : robot.color);
    material.emissive.setHex(emissive);
    material.transparent = opacity < 1;
    material.opacity = opacity;
    material.needsUpdate = true;
    if (robot.shadow !== shadow) {
      robot.shadowProxy.castShadow = shadow;
      robot.shadow = shadow;
    }
    // Drawn before the cones, so that a cone blends over the robot inside it.
    robot.root.traverse((o) => { if (o.isMesh) o.renderOrder = opacity < 1 ? 1 : 0; });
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
