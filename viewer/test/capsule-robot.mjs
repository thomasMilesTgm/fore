// Run in the viewer's browser/import map so these are Cinema's own Three.js classes.
import * as THREE from 'three';
import { capsuleRobot } from '../capsule-robot.js';

export function testCapsuleRobot() {
  let assertions = 0;
  const equal = (actual, expected) => {
    assertions++;
    if (JSON.stringify(actual) !== JSON.stringify(expected)) {
      throw new Error(`Expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`);
    }
  };
  const material = new THREE.MeshStandardMaterial({ color: 0xc9d2cc });
  const robot = capsuleRobot(material);
  robot.updateCapsules([{ a: [1, 2, 3], b: [1, 2, 5], radius: 0.2 }]);
  equal(robot.children.length, 3);
  equal(robot.position.toArray(), [0, 0, 0]);
  equal(robot.children[0].position.toArray(), [1, 2, 3]);
  equal(robot.children[2].position.toArray(), [1, 2, 4]);
  equal(robot.children[2].scale.toArray(), [0.2, 2, 0.2]);
  equal(robot.children.every(m => m.material === material), true);
  equal(material.opacity, 1);
  robot.updateCapsules([{ a: [0, 0, 0], b: [0, 0, 0], radius: 1 }]);
  equal(robot.children[2].visible, false);
  robot.updateCapsules([]);
  equal(robot.children.every(m => !m.visible), true);
  material.dispose();
  return assertions;
}
