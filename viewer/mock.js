// A made-up stream in the same shape the bridge will send, so the viewer can be built first.
//
// Frame: { t, robots: [{ id, model, cell, pose: { x, y, yaw }, joints: { name: value } }] }
// World frame: metres and radians, Z up, X along the line of cells.

const ARMS = [
  { id: "arm-a1", cell: "A", x: -1.7, y: 0, yaw: 0, phase: 0.0 },
  { id: "arm-a2", cell: "A", x: -0.9, y: 0, yaw: Math.PI, phase: 1.7 },
  { id: "arm-b1", cell: "B", x: 0.9, y: 0, yaw: 0, phase: 3.1 },
  { id: "arm-b2", cell: "B", x: 1.7, y: 0, yaw: Math.PI, phase: 4.4 },
];

function armJoints(t, phase) {
  const s = (rate, offset = 0) => Math.sin(rate * t + phase + offset);
  const grip = 0.02 + 0.02 * s(1.3);
  return {
    joint1: 0.9 * s(0.45),
    joint2: -1.0 + 0.45 * s(0.6, 1),
    joint3: -1.5 + 0.5 * s(0.8, 2),
    joint4: 0.5 * s(0.7, 3),
    joint5: 0.6 * s(0.9, 4),
    joint6: 1.2 * s(0.5, 5),
    finger_left: grip,
    finger_right: -grip,
  };
}

// The humanoid walks the aisle in front of both cells, turns, and walks back.
const WALK = { from: -2.5, to: 2.5, y: -0.8, speed: 0.45, turn: 1.6, stride: 5.2 };

function humanoid(t) {
  const leg = (WALK.to - WALK.from) / WALK.speed;
  const lap = 2 * (leg + WALK.turn);
  const u = t % lap;
  let x, yaw, moving = true;
  if (u < leg) {
    x = WALK.from + WALK.speed * u;
    yaw = 0;
  } else if (u < leg + WALK.turn) {
    x = WALK.to;
    yaw = (Math.PI * (u - leg)) / WALK.turn;
    moving = false;
  } else if (u < 2 * leg + WALK.turn) {
    x = WALK.to - WALK.speed * (u - leg - WALK.turn);
    yaw = Math.PI;
  } else {
    x = WALK.from;
    yaw = Math.PI + (Math.PI * (u - 2 * leg - WALK.turn)) / WALK.turn;
    moving = false;
  }
  const gait = moving ? 1 : 0.15;
  const p = WALK.stride * t;
  const side = (sign) => {
    const swing = Math.sin(p + (sign > 0 ? 0 : Math.PI));
    const lift = Math.max(0, Math.cos(p + (sign > 0 ? 0 : Math.PI)));
    const thigh = gait * (-0.12 - 0.32 * swing);
    const knee = gait * (0.22 + 0.5 * lift);
    return { thigh, knee, ankle: -(thigh + knee), arm: gait * 0.35 * swing };
  };
  const l = side(1), r = side(-1);
  return {
    id: "humanoid-1", model: "rpo", cell: x < 0 ? "A" : "B",
    pose: { x, y: WALK.y, yaw },
    joints: {
      left_thigh_pitch_joint: l.thigh, left_knee_joint: l.knee, left_ankle_pitch_joint: l.ankle,
      right_thigh_pitch_joint: r.thigh, right_knee_joint: r.knee, right_ankle_pitch_joint: r.ankle,
      left_arm_pitch_joint: l.arm, right_arm_pitch_joint: r.arm,
      left_arm_roll_joint: 0.12, right_arm_roll_joint: -0.12,
      left_elbow_pitch_joint: 0.3, right_elbow_pitch_joint: 0.3,
    },
  };
}

export function mockFrame(t) {
  const robots = ARMS.map((a) => ({
    id: a.id, model: "rebot_arm", cell: a.cell,
    pose: { x: a.x, y: a.y, yaw: a.yaw },
    joints: armJoints(t, a.phase),
  }));
  robots.push(humanoid(t));
  return { t, robots };
}

/** Calls onFrame at the display rate with made-up motion. Returns a function that stops it. */
export function mockStream(onFrame) {
  const start = performance.now();
  let running = true;
  const tick = (now) => {
    if (!running) return;
    onFrame(mockFrame((now - start) / 1000));
    requestAnimationFrame(tick);
  };
  requestAnimationFrame(tick);
  return () => { running = false; };
}
