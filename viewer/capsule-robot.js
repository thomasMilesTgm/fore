import * as THREE from './vendor/three/build/three.module.js';

const axis = new THREE.Vector3(0, 1, 0);
const sphere = new THREE.SphereGeometry(1, 16, 10);
const cylinder = new THREE.CylinderGeometry(1, 1, 1, 16);

// Published capsules already have world coordinates: this root stays at the world origin.
export function capsuleRobot(material) {
  const root = new THREE.Group();
  root.updateCapsules = (capsules) => {
    while (root.children.length < capsules.length * 3) {
      root.add(new THREE.Mesh(sphere, material), new THREE.Mesh(sphere, material),
        new THREE.Mesh(cylinder, material));
    }
    root.children.forEach((mesh, i) => { mesh.visible = i < capsules.length * 3; });
    capsules.forEach((c, i) => {
      const [a, b, tube] = root.children.slice(i * 3, i * 3 + 3);
      a.position.fromArray(c.a); b.position.fromArray(c.b);
      a.scale.setScalar(c.radius); b.scale.setScalar(c.radius);
      const direction = new THREE.Vector3().subVectors(b.position, a.position);
      const length = direction.length();
      tube.position.copy(a.position).add(b.position).multiplyScalar(0.5);
      tube.scale.set(c.radius, length, c.radius);
      tube.visible = length > 0;
      if (length > 0) tube.quaternion.setFromUnitVectors(axis, direction.divideScalar(length));
    });
  };
  return root;
}
