// Fore frames use metres and radians. Golf takes independent joints in its own order.
const DEGREES_PER_RADIAN = 180 / Math.PI;
const MM_PER_METRE = 1000;
export function poseInputs(joints, before, after, t, positions, base) {
  const blend = (a, b) => a + (b - a) * t;
  joints.forEach(({ name, kind }, i) => {
    const a = before.joints[name], b = after.joints[name];
    if (!Number.isFinite(a) || !Number.isFinite(b)) throw Error(`Missing or invalid joint: ${name}`);
    let angle = blend(a, b);
    // Recordings round radians to 0.001; the target's pi/2 stop becomes 1.571.
    // Only absorb that rounding interval, so larger invalid poses still fail.
    if (name === 'fall' && angle > Math.PI / 2 && angle <= Math.PI / 2 + 0.0005) {
      angle = Math.PI / 2;
    }
    positions[i] = angle * (kind === 'prismatic' ? MM_PER_METRE : DEGREES_PER_RADIAN);
  });
  for (const [i, key] of ['x', 'y', 'z'].entries()) {
    base[i] = blend(before.pose[key], after.pose[key]) * MM_PER_METRE;
  }
  const a = before.pose.yaw, b = after.pose.yaw;
  base[3] = (a + Math.atan2(Math.sin(b - a), Math.cos(b - a)) * t) * DEGREES_PER_RADIAN;
  if (!base.every(Number.isFinite)) throw Error('Invalid base pose');
}

// A model or pose failure must leave published capsules available and explain why.
export function useCapsules(robot, error, report) {
  robot.capsuleOnly = true;
  robot.failure = error.message ?? String(error);
  for (const model of [robot.visual, robot.collision]) if (model) model.hidden = true;
  report(robot, robot.failure);
}
