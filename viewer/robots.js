// Golf robot assemblies, posed from ground truth, with published capsule fallback.

import * as THREE from "three";
import { capsuleRobot } from "./capsule-robot.js";
import { cinema } from "./runtime.js";
import { placementTargets, place } from "./assembly-placements.js";
import { poseInputs, useCapsules } from "./robot-pose.js";
export { loadModels } from "./robot-model.js";

// Models come from local models/ or their pinned upstream sources. Colours and the rough
// sizes used for picking and labels are the viewer's own.
const MODELS = {
  golfer: { color: 0xe9e4d8, height: 1.32, girth: 0.3 },
  target: { color: 0xe9e4d8, height: 1.32, girth: 0.3 },
  "golf-ball": { color: 0xffff55, height: 0.1, girth: 0.12 },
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

const lerp = (a, b, t) => a + (b - a) * t;
// From angle `a` to angle `b` the short way round.
const lerpAngle = (a, b, t) => a + Math.atan2(Math.sin(b - a), Math.cos(b - a)) * t;

export class Robots {
  constructor(world, onFailure) {
    this.onFailure = onFailure;
    this.world = world;
    this.list = [];
    this.byId = new Map();
    this.pickables = [];
    this.mode = "meshes";
  }

  // Replaces every robot with those of a hello: [{ id, name, model, cell }].
  reset(robots) {
    for (const robot of this.list) {
      this.world.remove(robot.root, robot.published, robot.handle, robot.shadowProxy);
      if (robot.marker) {
        this.world.remove(robot.marker);
        robot.marker.geometry.dispose(); robot.marker.material.dispose();
      }
      robot.shadowProxy.geometry.dispose();
      robot.shadowProxy.material.dispose();
      for (const material of robot.materials) material.dispose();
      cinema.setDisplayLayer(`robot-${robot.id}`, null);
      robot.handle.geometry.dispose();
      robot.handle.material.dispose();
      robot.poseState?.free();
      robot.visual?.remove();
      robot.collision?.remove();
    }
    this.list = [];
    this.byId.clear();
    for (const info of robots) {
      const { color, height, girth } = MODELS[info.model] ?? MODELS.rebot_arm;
      const material = new THREE.MeshStandardMaterial({ color, roughness: 0.55, metalness: 0.15, side: THREE.DoubleSide });
      const root = capsuleRobot(material);
      const materials = [material];
      root.traverse((o) => {
        if (!o.isMesh) return;
        o.material = material;
        // Capsules use the cheap shadow proxy below.
        o.castShadow = false; o.receiveShadow = false;
      });
      root.visible = false;
      const published = root;
      published.visible = false;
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
      const marker = info.model === 'golf-ball' ? new THREE.Mesh(
        new THREE.SphereGeometry(0.07, 16, 8),
        new THREE.MeshBasicMaterial({ color: 0xffff55, transparent: true, opacity: 0.9, fog: false, wireframe: true, depthWrite: false }),
      ) : null;
      if (marker) { marker.visible = false; this.world.add(marker); }
      const robot = {
        marker,
        capsuleOnly: true, id: info.id, name: info.name, model: info.model, color, height, root, published, handle, shadowProxy, material, materials,
        look: "solid", stale: false, heard: false, cell: info.cell,
        // Where it stands now, in the data's frame.
        x: 0, y: 0,
      };
      this.list.push(robot);
      this.byId.set(info.id, robot);
    }
    this.pickables = this.list.map((robot) => robot.handle);
  }

  async install(name, template) {
    for (const robot of this.list.filter(robot => robot.model === name && !robot.visual && !robot.installing)) {
      robot.installing = true;
      try {
        const visual = await cinema.load(new File([template.visual], `${robot.name}.golf-transfer`));
        if (this.byId.get(robot.id) !== robot) { visual.remove(); return; }
        robot.visual = visual;
        robot.visual.hidden = true;
        const collision = await cinema.load(new File([template.collision], `${robot.name}-collision.golf-transfer`));
        if (this.byId.get(robot.id) !== robot) { collision.remove(); return; }
        robot.collision = collision;
        robot.collision.hidden = true;
        cinema.tree.setModelInfo(robot.visual.name, { label: robot.name });
        cinema.tree.setModelInfo(robot.collision.name, { label: `${robot.name} collision`, listed: false });
        robot.visualTargets = placementTargets(robot.visual, template.links);
        robot.collisionTargets = placementTargets(robot.collision, template.links);
        robot.links = template.links;
        robot.joints = template.joints;
        robot.poseState = template.robot.pose();
        robot.positions = new Float64Array(template.joints.length);
        robot.base = new Float64Array(4);
        robot.placements = robot.poseState.placements();
        robot.capsuleOnly = false;
        robot.dressed = false;
      } catch (error) {
        if (this.byId.get(robot.id) === robot) useCapsules(robot, error, this.onFailure);
      } finally { robot.installing = false; }
    }
  }

  // Poses every robot between two frames' ground truth: `t` is 0 at `from` and 1 at `to`.
  pose(from, to, t) {
    for (const robot of this.list) {
      const b = to.truthById.get(robot.id);
      const a = from.truthById.get(robot.id) ?? b;
      if (robot.heard !== (b !== undefined)) robot.dressed = false;
      robot.heard = b !== undefined;
      robot.published.visible = robot.heard && (robot.capsuleOnly || this.mode === "capsules");
      robot.shadowProxy.visible = robot.heard && (robot.capsuleOnly || this.mode === "capsules");
      if (!b) { if (robot.marker) robot.marker.visible = false; this.dress(robot, robot.look); continue; }
      robot.x = lerp(a.pose.x, b.pose.x, t);
      robot.y = lerp(a.pose.y, b.pose.y, t);
      if (robot.marker) { robot.marker.visible = true; robot.marker.position.set(robot.x, robot.y, lerp(a.pose.z, b.pose.z, t)); }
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
        try {
          poseInputs(robot.joints, a, b, t, robot.positions, robot.base);
          const changed = !robot.lastPositions || robot.positions.some((v, i) => v !== robot.lastPositions[i])
            || robot.base.some((v, i) => v !== robot.lastBase[i]);
          if (changed) {
            robot.poseState.update(robot.positions, robot.base);
            robot.poseState.placements();
            place(robot.visual, robot.visualTargets, robot.placements);
            place(robot.collision, robot.collisionTargets, robot.placements);
            if (!robot.activated) {
              robot.visual.hidden = false; robot.collision.hidden = false;
              robot.activated = true;
            }
            robot.lastPositions ??= new Float64Array(robot.positions.length);
            robot.lastBase ??= new Float64Array(4);
            robot.lastPositions.set(robot.positions); robot.lastBase.set(robot.base);
          }
          robot.current = { ...b, pose: { x: robot.x, y: robot.y,
            z: lerp(a.pose.z, b.pose.z, t), yaw: lerpAngle(a.pose.yaw, b.pose.yaw, t) },
            joints: Object.fromEntries(Object.entries(b.joints).map(([name, value]) =>
              [name, lerp(a.joints[name] ?? value, value, t)])) };
        } catch (error) {
          useCapsules(robot, error, this.onFailure);
          robot.published.updateCapsules(to.twinsById.get(robot.id)?.capsules ?? []);
          robot.published.visible = robot.heard;
        }
      }
      robot.handle.position.set(robot.x, robot.y, lerp(a.pose.z, b.pose.z, t) + robot.height / 2);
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
      if (robot.current) truthById.set(robot.id, robot.current);
    }
    return { ...frame, truthById };
  }

  // Sets how a robot is drawn. Materials are only touched when something changes.
  dress(robot, look, stale = robot.stale) {
    if (robot.look === look && robot.stale === stale && robot.dressed) return;
    const { opacity, emissive, shadow } = LOOKS[look];
    if (robot.visual && robot.collision &&
        (robot.visibilityMode !== this.mode || robot.visibilityHeard !== robot.heard)) {
      robot.visual.hidden = !robot.heard || robot.capsuleOnly || !['meshes', 'overlay'].includes(this.mode);
      robot.collision.hidden = !robot.heard || robot.capsuleOnly || !['collision', 'overlay'].includes(this.mode);
      robot.visibilityMode = this.mode;
      robot.visibilityHeard = robot.heard;
    }
    if (robot.visual && robot.collision && robot.displayMode !== robot.treeMode) {
      cinema.tree.setModelInfo(robot.visual.name, { label: robot.name, listed: this.mode !== 'collision' });
      cinema.tree.setModelInfo(robot.collision.name, { label: robot.name, listed: this.mode === 'collision' });
      robot.treeMode = this.mode;
    }
    for (const material of robot.materials) {
      material.color.setHex(stale ? STALE_COLOR : (material.userData.baseColor ?? robot.color));
      material.emissive.setHex(emissive);
      material.opacity = opacity * (material.userData.baseOpacity ?? 1);
      material.transparent = material.opacity < 1;
      material.needsUpdate = true;
    }
    if (robot.visual && robot.collision) cinema.setDisplayLayer(`robot-${robot.id}`, [
      { target: robot.visual, style: { faceOpacity: opacity, edgeOpacity: 0,
        ...(stale ? { color: '#6d7772' } : {}) } },
      { target: robot.collision, style: { faceOpacity: this.mode === 'overlay' ? 0.22 : opacity,
        edgeOpacity: 0, color: '#6fcf9b' } },
    ]);
    if (robot.shadow !== shadow) {
      robot.shadowProxy.castShadow = shadow;
      robot.shadow = shadow;
    }
    // Drawn before the cones, so that a cone blends over the robot inside it.
    for (const root of new Set([robot.root, robot.published])) {
      root.traverse((o) => {
        if (!o.isMesh) return;
        o.renderOrder = opacity < 1 ? 1 : 0;
        o.castShadow = false;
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
