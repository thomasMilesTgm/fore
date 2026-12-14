// Display-only conditional flight. A single loft avoids overlapping transparent spheres.
import * as THREE from 'three';
import { ageColor } from './cones.js';

export class Trajectory {
  constructor(world) {
    this.mesh = new THREE.Mesh(new THREE.BufferGeometry(), new THREE.MeshBasicMaterial({
      vertexColors: true, transparent: true, opacity: 0.32, depthWrite: false,
      side: THREE.DoubleSide, fog: false,
    }));
    this.mesh.name = 'trajectory-cone';
    this.mesh.visible = false;
    // These display shells must never participate in pointer picking.
    this.mesh.raycast = () => {};
    world.add(this.mesh);
  }

  set(cone) {
    if (cone === this.cone) return;
    this.cone = cone;
    this.mesh.visible = Boolean(cone?.samples?.length > 1);
    if (!this.mesh.visible) return;
    const samples = cone.samples, sides = 16;
    const positions = [], colors = [], indices = [];
    const tangent = new THREE.Vector3(), normal = new THREE.Vector3(), binormal = new THREE.Vector3();
    const color = new THREE.Color();
    for (let i = 0; i < samples.length; i++) {
      const s = samples[i], a = samples[Math.max(0, i - 1)], b = samples[Math.min(samples.length - 1, i + 1)];
      tangent.set(b[1] - a[1], b[2] - a[2], b[3] - a[3]).normalize();
      normal.set(0, 1, 0);
      if (Math.abs(tangent.y) > 0.95) normal.set(1, 0, 0);
      binormal.crossVectors(tangent, normal).normalize();
      normal.crossVectors(binormal, tangent).normalize();
      ageColor(s[0] * 1000, color);
      for (let j = 0; j < sides; j++) {
        const angle = j * 2 * Math.PI / sides;
        for (let k = 0; k < 3; k++) positions.push(s[k + 1] + s[4] *
          (normal.getComponent(k) * Math.cos(angle) + binormal.getComponent(k) * Math.sin(angle)));
        colors.push(color.r, color.g, color.b);
        if (i > 0) {
          const p = i * sides + j, q = i * sides + (j + 1) % sides;
          indices.push(p - sides, q - sides, p, p, q - sides, q);
        }
      }
    }
    const geometry = new THREE.BufferGeometry();
    geometry.setAttribute('position', new THREE.Float32BufferAttribute(positions, 3));
    geometry.setAttribute('color', new THREE.Float32BufferAttribute(colors, 3));
    geometry.setIndex(indices);
    this.mesh.geometry.dispose();
    this.mesh.geometry = geometry;
  }
}
