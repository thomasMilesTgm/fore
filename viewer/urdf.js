import URDFLoader from './vendor/urdf-loader/src/URDFLoader.js';

// Joint names in frames are the bridge's URDF names, already in metres and radians.
export function parseRobot(text, url, manager, loadMesh, collision = false) {
  const loader = new URDFLoader(manager);
  loader.workingPath = new URL('.', url).href;
  loader.loadMeshCb = loadMesh;
  loader.parseVisual = !collision;
  loader.parseCollision = collision;
  const robot = loader.parse(text);
  if (!robot) throw new Error(`Invalid URDF: ${url}`);
  for (const joint of Object.values(robot.joints)) joint.ignoreLimits = true;
  return robot;
}

export function poseRobot(robot, pose, joints) {
  robot.position.set(pose.x, pose.y, pose.z);
  robot.rotation.z = pose.yaw;
  robot.setJointValues(joints);
  robot.updateMatrixWorld(true);
}
