//! The stand-in robot's motion and its controller's speed rule.
//!
//! A script says where each joint should be as its own clock runs. The joints follow through a
//! rate limiter, so whatever a script asks for, no joint and no base moves faster than the caps
//! in [`Limits`] that the cones are built on. The twin's answer scales the limiter, not the
//! script's clock: a robot held back falls behind its script and catches up when the script
//! next leads it somewhere clear.
//!
//! Nothing here reads a clock: every step takes the time since the last.

use std::f64::consts::PI;
use std::f64::consts::TAU;
use std::time::Duration;

use crate::joints::Tree;
use crate::local::Answer;
use crate::model::Limits;
use crate::time::NANOSECONDS_PER_SECOND;
use crate::wire::Model;
use crate::wire::Pose;

/// The period of the robot's control loop, which is also the step a plan is worked out in.
pub const CONTROL_PERIOD: Duration = Duration::from_millis(10);
/// How far ahead a robot's plan looks, in milliseconds.
pub const HORIZON_MS: u16 = 200;
/// The gap to a neighbour's cone under which the controller stops the robot, in metres.
pub const MARGIN_M: f32 = 0.05;
/// The gap above which the controller lets the robot move at full speed, in metres.
pub const SLOW_DOWN_M: f32 = 0.15;
/// The longest one step moves the robot for, in nanoseconds: two control periods. A loop that
/// wakes later than that loses the time, so the robot never moves far on an old answer.
pub const MAX_STEP_NS: u64 = 2 * CONTROL_PERIOD_NS;

const CONTROL_PERIOD_NS: u64 = CONTROL_PERIOD.as_nanos() as u64;
const PLAN_STEPS: u128 =
    Duration::from_millis(HORIZON_MS as u64).as_nanos() / CONTROL_PERIOD.as_nanos();

/// The share of a joint's rate cap a script asks for at its fastest, which leaves the rest for
/// catching up.
const SCRIPT_RATE_SHARE: f64 = 0.8;
/// The peak speed of a smoothstep move, as a multiple of its mean speed.
const SMOOTHSTEP_PEAK: f64 = 1.5;
/// How much longer each seed makes an arm wait at its pick position, in seconds, so that two
/// arms drift in and out of step.
const SEED_WAIT_S: f64 = 1.;

/// Corners of the demo route; each vertical leg passes through one cell centre.
pub const FIGURE8: [(f64, f64); 8] = [
    (-2.2, -1.8),
    (-2.2, 2.5),
    (-0.3, 2.5),
    (0., 0.),
    (2.2, -1.8),
    (2.2, 2.5),
    (0.3, 2.5),
    (0., 0.),
];
const YIELD_NEAR_NS: u64 = 2_500_000_000;
const YIELD_MIN_HOLD_NS: u64 = 2_000_000_000;
const YIELD_RELEASE_EXTRA_M: f32 = 0.4;
const TUCK_TURN_RAD: f64 = 2.8;
const WORK_FOLD_RAD: f64 = -2.8;
const TUCK_WRIST_RAD: f64 = 0.3;
pub const DEFAULT_YIELD_GAP_M: f32 = 0.6;
pub const CELL_A_YIELD_GAP_M: f32 = 0.2;
pub const CELL_B_YIELD_GAP_M: f32 = 1.4;
pub const CELL_HALF_SPACING_M: f32 = 0.85;
const APPROACH_HALF_WIDTH_M: f32 = 0.4;
// Treat sub-10-nanometre route residue as arrival to avoid normalising a near-zero leg.
const ROUTE_EPSILON_M: f64 = 1e-8;
// Skip negligible heading corrections to avoid spending a control tick on rounding noise.
const ROUTE_EPSILON_RAD: f64 = 1e-8;
const WALK_X_MIN: f64 = -2.5;
const WALK_X_MAX: f64 = 2.5;
/// The distance the humanoid covers in one cycle of its gait, in metres.
const STRIDE_M: f64 = 0.6;
/// How far the humanoid's gait advances for each radian it turns on the spot, in metres.
const TURN_STRIDE_M_PER_RAD: f64 = 0.2;
/// Gait amplitudes and the elbows' fixed bend, in radians.
const THIGH_SWING: f64 = 0.35;
const KNEE_LIFT: f64 = 0.5;
const ARM_SWING: f64 = 0.3;
const ELBOW_BEND: f64 = -0.3;

#[derive(Debug, thiserror::Error)]
pub enum MotionError {
    #[error(
        "there is no motion script named {0:?}: the scripts are still, reach, walk and figure8"
    )]
    UnknownScript(String),
    #[error("the {script} script moves joint `{joint}`, which the URDF does not have")]
    NoJoint {
        script: &'static str,
        joint: &'static str,
    },
    #[error("a rate scale is from 0 to 1, and {0} is not")]
    BadRateScale(f64),
    #[error("restart gap {0} requires a walker and a finite gap at least SLOW_DOWN_M")]
    BadRestartGap(f32),
    #[error("stop gap {0} must be finite and at least MARGIN_M")]
    BadStopGap(f32),
    #[error("the walk is along x from {WALK_X_MIN} to {WALK_X_MAX}, and it cannot start at {0}")]
    OffTheWalk(f32),
}

/// The value nearest `target` that is no more than `max_step` from `previous`. The difference
/// from `previous` is within `max_step` exactly, not to rounding.
pub fn limited(previous: f32, target: f32, max_step: f64) -> f32 {
    let wanted = f64::from(target) - f64::from(previous);
    if wanted.abs() <= max_step {
        return target;
    }
    let next = (f64::from(previous) + max_step.copysign(wanted)) as f32;
    // The differences of `f32`s are exact as `f64`. Rounding to `f32` can land up to half a
    // step of `f32` too far, and the value one nearer `previous` is then within.
    match (f64::from(next) - f64::from(previous)).abs() > max_step {
        true if wanted > 0. => next.next_down(),
        true => next.next_up(),
        false => next,
    }
}

/// The share of its full speed the controller allows: none at [`MARGIN_M`] or less and all of
/// it from [`SLOW_DOWN_M`], in proportion between. A certified retreat may move below
/// the margin, in proportion to its minimum clearance gain.
pub fn speed_scale(answer: Answer) -> f64 {
    speed_scale_with_stop(answer, MARGIN_M)
}

fn speed_scale_with_stop(answer: Answer, stop_gap: f32) -> f64 {
    match answer {
        Answer::NoNeighbours => 1.,
        Answer::Untrusted { .. } => 0.,
        Answer::Measured {
            gap_m,
            retreat_gain_m,
            ..
        } => {
            let share = (f64::from(gap_m) - f64::from(stop_gap))
                / (f64::from(SLOW_DOWN_M) - f64::from(MARGIN_M));
            // A gap that is not a number allows nothing.
            let retreat = if retreat_gain_m.is_finite() && retreat_gain_m > 0. {
                f64::from(retreat_gain_m / MARGIN_M).min(1.)
            } else {
                0.
            };
            (if share > 0. { share.min(1.) } else { 0. }).max(retreat)
        }
    }
}

pub fn seconds(ns: u64) -> f64 {
    ns as f64 / NANOSECONDS_PER_SECOND as f64
}

/// Where an arm's script holds still: its six turning joints, and how far each finger is open.
struct ArmWaypoint {
    joints: [f64; 6],
    grip: f64,
    /// How long the script stays here before it moves on, in seconds.
    wait_s: f64,
}

const ARM_JOINTS: [&str; 8] = [
    "joint1",
    "joint2",
    "joint3",
    "joint4",
    "joint5",
    "joint6",
    "finger_left",
    "finger_right",
];
const OPEN: f64 = 0.04;
const CLOSED: f64 = 0.005;

/// Pick at the arm's left, carry across, place in front, where the next arm along the line
/// places too.
const REACH: [ArmWaypoint; 4] = [
    ArmWaypoint {
        joints: [2., -1.2, -0.9, 0.3, 0., 0.],
        grip: OPEN,
        wait_s: 0.5,
    },
    ArmWaypoint {
        joints: [2., -1.2, -0.9, 0.3, 0., 0.],
        grip: CLOSED,
        wait_s: 0.2,
    },
    ArmWaypoint {
        joints: [0., -1., -0.65, 0., 0., 1.],
        grip: CLOSED,
        wait_s: 0.5,
    },
    ArmWaypoint {
        joints: [0., -1., -0.65, 0., 0., 1.],
        grip: OPEN,
        wait_s: 0.2,
    },
];

impl ArmWaypoint {
    fn positions(&self) -> [f64; 8] {
        let [a, b, c, d, e, f] = self.joints;
        [a, b, c, d, e, f, self.grip, -self.grip]
    }
}

/// One leg of a cycle of waypoints: a wait at `from`, then a smoothstep move to the next.
#[derive(Clone, Debug)]
struct Leg {
    from: Vec<f64>,
    wait_s: f64,
    move_s: f64,
}

/// One joint's part in the humanoid's gait:
/// `bias + sine × sin(φ + phase) + lift × max(0, cos(φ + phase))` at gait angle φ.
struct Swing {
    joint: &'static str,
    phase: f64,
    bias: f64,
    sine: f64,
    lift: f64,
}

impl Swing {
    const fn new(joint: &'static str, phase: f64, bias: f64, sine: f64, lift: f64) -> Self {
        Self {
            joint,
            phase,
            bias,
            sine,
            lift,
        }
    }

    fn at(&self, gait: f64) -> f64 {
        let angle = gait + self.phase;
        self.bias + self.sine * angle.sin() + self.lift * angle.cos().max(0.)
    }
}

/// Each leg swings forward with its knee lifted while the arm on the other side swings forward.
const GAIT: [Swing; 8] = [
    Swing::new("left_thigh_pitch_joint", 0., 0., -THIGH_SWING, 0.),
    Swing::new("left_knee_joint", 0., 0., 0., KNEE_LIFT),
    Swing::new("right_thigh_pitch_joint", PI, 0., -THIGH_SWING, 0.),
    Swing::new("right_knee_joint", PI, 0., 0., KNEE_LIFT),
    Swing::new("left_arm_pitch_joint", PI, 0., -ARM_SWING, 0.),
    Swing::new("right_arm_pitch_joint", 0., 0., -ARM_SWING, 0.),
    Swing::new("left_elbow_pitch_joint", 0., ELBOW_BEND, 0., 0.),
    Swing::new("right_elbow_pitch_joint", 0., ELBOW_BEND, 0., 0.),
];

#[derive(Clone, Debug)]
enum Script {
    Still,
    /// A cycle of waypoints in joint space.
    Reach {
        legs: Vec<Leg>,
        /// Seconds into the cycle.
        clock_s: f64,
    },
    /// Back and forth along X, turning on the spot at each end.
    Walk {
        y: f64,
        route: Option<usize>,
        laps: u32,
        /// The place of each of [`GAIT`]'s joints in the robot's joint order.
        joints: Vec<usize>,
        x: f64,
        yaw: f64,
        /// Whether the leg being walked, or turned to, heads toward [`WALK_X_MAX`].
        toward_max: bool,
        turning: bool,
        /// The distance the gait has covered, in metres.
        walked_m: f64,
    },
}

#[derive(Clone, Debug)]
struct Yield {
    gap: f32,
    tuck: Vec<f64>,
    watch_plan: Vec<f32>,
    tucking: bool,
    held_since: u64,
    near_since: Option<u64>,
}

/// A robot following a script within its limits and rate caps.
#[derive(Clone, Debug)]
pub struct Motion {
    target: Option<(Pose, Vec<f64>)>,
    retreat: Option<Vec<f32>>,
    target_gait: Option<(Vec<usize>, f64)>,
    yielding: Option<Yield>,
    restart_gap: Option<f32>,
    stop_gap: f32,
    stopped: bool,
    script: Script,
    joints: Vec<f32>,
    pose: Pose,
    /// Each joint's lowest and highest position.
    ranges: Vec<(f32, f32)>,
    /// Each joint's rate cap, in radians or metres per second.
    rates: Vec<f64>,
    limits: Limits,
    rate_scale: f64,
}

impl Motion {
    /// A robot of `model` with its base at `base`, starting where `script` starts.
    ///
    /// `rate_scale`, from 0 to 1, slows the script and lowers every rate cap. `seed` sets how
    /// long an arm's cycle is, so that arms with different seeds drift in and out of step.
    pub fn new(
        model: Model,
        tree: &Tree,
        base: Pose,
        script: &str,
        seed: u32,
        rate_scale: f64,
    ) -> Result<Self, MotionError> {
        if !(0. ..=1.).contains(&rate_scale) {
            return Err(MotionError::BadRateScale(rate_scale));
        }
        let base = Pose {
            yaw: if f64::from(base.yaw).abs() > TAU {
                let (sin, cos) = f64::from(base.yaw).sin_cos();
                sin.atan2(cos) as f32
            } else {
                base.yaw
            },
            ..base
        };
        let limits = Limits::of(model);
        let moving = tree.moving_joints();
        let rates = moving
            .iter()
            .map(|(_, motion)| limits.joint_rate(motion))
            .collect::<Vec<_>>();
        let place = |script, joint: &'static str| {
            moving
                .iter()
                .position(|(known, _)| known.name == joint)
                .ok_or(MotionError::NoJoint { script, joint })
        };
        let script = match script {
            "still" => Script::Still,
            "reach" => {
                let places = ARM_JOINTS
                    .iter()
                    .map(|joint| place("reach", joint))
                    .collect::<Result<Vec<_>, _>>()?;
                let stops = REACH.each_ref().map(|waypoint| {
                    let mut positions = vec![0.; moving.len()];
                    places
                        .iter()
                        .zip(waypoint.positions())
                        .for_each(|(place, position)| positions[*place] = position);
                    positions
                });
                let legs = (0..REACH.len())
                    .map(|at| {
                        let (from, to) = (&stops[at], &stops[(at + 1) % REACH.len()]);
                        let move_s = from
                            .iter()
                            .zip(to)
                            .zip(&rates)
                            .map(|((from, to), rate)| {
                                (to - from).abs() * SMOOTHSTEP_PEAK / (rate * SCRIPT_RATE_SHARE)
                            })
                            .fold(0., f64::max);
                        let seed_wait_s = match at {
                            0 => f64::from(seed) * SEED_WAIT_S,
                            _ => 0.,
                        };
                        Leg {
                            from: from.clone(),
                            wait_s: REACH[at].wait_s + seed_wait_s,
                            move_s,
                        }
                    })
                    .collect();
                Script::Reach { legs, clock_s: 0. }
            }
            "walk" if !(WALK_X_MIN..=WALK_X_MAX).contains(&f64::from(base.x)) => {
                return Err(MotionError::OffTheWalk(base.x));
            }
            "walk" | "figure8" => Script::Walk {
                y: f64::from(base.y),
                route: (script == "figure8").then_some(0),
                laps: 0,
                joints: GAIT
                    .iter()
                    .map(|swing| place("walk", swing.joint))
                    .collect::<Result<_, _>>()?,
                x: f64::from(base.x),
                yaw: f64::from(base.yaw),
                toward_max: true,
                turning: base.yaw != 0.,
                walked_m: 0.,
            },
            other => return Err(MotionError::UnknownScript(other.to_owned())),
        };
        let ranges = moving
            .iter()
            .map(|(_, motion)| motion.limits_as_f32())
            .collect::<Vec<_>>();
        let joints = script
            .targets(moving.len())
            .iter()
            .zip(&ranges)
            .map(|(target, (lower, upper))| (*target as f32).clamp(*lower, *upper))
            .collect();
        Ok(Self {
            target: None,
            retreat: None,
            target_gait: None,
            yielding: None,
            restart_gap: None,
            stop_gap: MARGIN_M,
            stopped: false,
            pose: Pose {
                x: script.base_x().map_or(base.x, |x| x as f32),
                ..base
            },
            script,
            joints,
            ranges,
            rates,
            limits,
            rate_scale,
        })
    }

    pub fn set_restart_gap(&mut self, gap: f32) -> Result<(), MotionError> {
        if !(matches!(self.script, Script::Walk { .. })
            || (self.target.is_some() && self.limits.base_speed > 0.))
            || !gap.is_finite()
            || gap < SLOW_DOWN_M
        {
            return Err(MotionError::BadRestartGap(gap));
        }
        self.restart_gap = Some(gap);
        Ok(())
    }

    /// Add conservative stand-off so another robot can retreat before its future cone overlaps.
    pub fn set_stop_gap(&mut self, gap: f32) -> Result<(), MotionError> {
        if !gap.is_finite() || gap < MARGIN_M {
            return Err(MotionError::BadStopGap(gap));
        }
        self.stop_gap = gap;
        Ok(())
    }

    /// A stopped walker waits for a wider gap unless the plan certifies a retreat.
    pub fn speed_scale(&mut self, answer: Answer) -> f64 {
        self.retreat = None;
        if matches!(answer, Answer::Measured { retreat_gain_m, .. } if retreat_gain_m > 0.) {
            self.retreat = Some(self.plan());
        }
        let scale = speed_scale_with_stop(answer, self.stop_gap);
        if let Some(restart_gap) = self.restart_gap {
            if scale == 0. {
                self.stopped = true;
            } else if matches!(answer, Answer::NoNeighbours)
                || matches!(answer, Answer::Measured { gap_m, retreat_gain_m, .. } if gap_m >= restart_gap || retreat_gain_m > 0.)
            {
                self.stopped = false;
            }
            if self.stopped {
                return 0.;
            }
        }
        scale
    }

    /// Enable an arm's advisory yield policy. All targets still use the normal limiter.
    pub fn enable_yield(&mut self, tree: &Tree, gap: f32) -> Result<(), MotionError> {
        let mut tuck = vec![0.; self.joints.len()];
        let values = [
            TUCK_TURN_RAD * f64::from(self.pose.yaw).cos().signum(),
            WORK_FOLD_RAD,
            WORK_FOLD_RAD,
            TUCK_WRIST_RAD,
            0.,
            0.,
            OPEN,
            -OPEN,
        ];
        for ((joint, _), target) in tree.moving_joints().iter().zip(&mut tuck) {
            if let Some(i) = ARM_JOINTS.iter().position(|name| *name == joint.name) {
                *target = values[i];
            }
        }
        // A yield-enabled work cycle reaches into the gap; the two-arm tutorial keeps REACH.
        if let Script::Reach { legs, .. } = &mut self.script {
            for (name, value) in [
                ("joint1", 0.),
                ("joint2", WORK_FOLD_RAD),
                ("joint3", WORK_FOLD_RAD),
            ] {
                let index = tree
                    .moving_joints()
                    .iter()
                    .position(|(joint, _)| joint.name == name)
                    .ok_or(MotionError::NoJoint {
                        script: "yield",
                        joint: name,
                    })?;
                for leg in &mut *legs {
                    leg.from[index] = value;
                }
                self.joints[index] = value as f32;
            }
        }
        self.yielding = Some(Yield {
            gap,
            watch_plan: self.joints.clone(),
            tuck,
            tucking: false,
            held_since: 0,
            near_since: None,
        });
        Ok(())
    }

    /// Select a target from a watched-cone answer. A changed plan must be queried before moving.
    pub fn observe(&mut self, now_ns: u64, answer: Answer) -> bool {
        let Some(yielding) = &mut self.yielding else {
            return false;
        };
        let gap = match answer {
            Answer::Measured { gap_m, .. } => Some(gap_m),
            Answer::NoNeighbours => Some(f32::INFINITY),
            Answer::Untrusted { .. } => None,
        };
        let watched_pose = match answer {
            Answer::Measured { watched_pose, .. } => watched_pose,
            _ => None,
        };
        let centre_x = self.pose.x + CELL_HALF_SPACING_M * self.pose.yaw.cos();
        let approaching = watched_pose.is_some_and(|pose| {
            (pose.x - centre_x).abs() <= APPROACH_HALF_WIDTH_M && pose.y < self.pose.y
        });
        let passed = watched_pose.is_some_and(|pose| pose.y > self.pose.y)
            || matches!(answer, Answer::NoNeighbours);
        let before = yielding.tucking;
        if yielding.tucking {
            if passed
                && now_ns.saturating_sub(yielding.held_since) >= YIELD_MIN_HOLD_NS
                && gap.is_some_and(|gap| gap > yielding.gap + YIELD_RELEASE_EXTRA_M)
            {
                yielding.tucking = false;
                yielding.near_since = None;
            }
        } else if approaching
            && (gap.is_some_and(|gap| gap < yielding.gap)
                || (yielding.near_since.is_some()
                    && gap.is_some_and(|gap| gap <= yielding.gap + YIELD_RELEASE_EXTRA_M)))
        {
            let since = *yielding.near_since.get_or_insert(now_ns);
            if now_ns.saturating_sub(since) >= YIELD_NEAR_NS {
                yielding.tucking = true;
                yielding.held_since = now_ns;
            }
        } else {
            yielding.near_since = None;
        }
        before != yielding.tucking
    }

    /// A fixed work pose makes the yield distance independent of the chosen tuck target.
    /// This advisory geometry cannot authorize motion.
    pub fn watch_plan(&self) -> Vec<f32> {
        self.yielding
            .as_ref()
            .map_or_else(|| self.plan(), |yielding| yielding.watch_plan.clone())
    }

    pub fn tucking(&self) -> bool {
        self.yielding
            .as_ref()
            .is_some_and(|yielding| yielding.tucking)
    }

    pub fn tucked(&self) -> bool {
        self.yielding.as_ref().is_some_and(|yielding| {
            yielding.tucking
                && self
                    .joints
                    .iter()
                    .zip(&yielding.tuck)
                    .all(|(actual, target)| *actual == *target as f32)
        })
    }

    pub fn enable_target_gait(&mut self, tree: &Tree) -> Result<(), MotionError> {
        let moving = tree.moving_joints();
        let places = GAIT[..4]
            .iter()
            .map(|swing| {
                moving
                    .iter()
                    .position(|(joint, _)| joint.name == swing.joint)
                    .ok_or(MotionError::NoJoint {
                        script: "jobs",
                        joint: swing.joint,
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        self.target_gait = Some((places, 0.));
        Ok(())
    }

    pub fn target(&mut self, pose: Pose, joints: &[f32]) {
        self.target = Some((pose, joints.iter().map(|v| f64::from(*v)).collect()));
    }

    /// Initial configuration, before any state is published.
    pub fn start_at(&mut self, pose: Pose, joints: &[f32]) {
        self.pose = pose;
        self.joints = joints.to_vec();
        self.target(pose, joints);
    }

    pub fn arrived(&self) -> bool {
        self.target.as_ref().is_some_and(|(pose, joints)| {
            self.pose == *pose && self.joints.iter().zip(joints).all(|(a, b)| *a == *b as f32)
        })
    }

    pub fn near_target(&self, tolerance: f32) -> bool {
        self.target.as_ref().is_some_and(|(pose, joints)| {
            self.pose == *pose
                && self
                    .joints
                    .iter()
                    .zip(joints)
                    .all(|(a, b)| (*a - *b as f32).abs() <= tolerance)
        })
    }

    pub fn joints(&self) -> &[f32] {
        &self.joints
    }

    pub fn pose(&self) -> Pose {
        self.pose
    }

    /// Each joint's rate cap at this motion's rate scale, in radians or metres per second.
    pub fn rate_caps(&self) -> Vec<f64> {
        self.rates
            .iter()
            .map(|rate| rate * self.rate_scale)
            .collect()
    }

    /// Moves on by `dt_ns`, or [`MAX_STEP_NS`] if that is less, with the controller allowing
    /// `speed_scale` of full speed.
    ///
    /// No joint moves more than its rate cap times that time, nor the base more than its
    /// walking speed and turn rate times it, exactly. A `speed_scale` outside 0 to 1, or not a
    /// number, counts as the nearer of the two, or 0.
    pub fn step(&mut self, dt_ns: u64, speed_scale: f64) {
        let dt_s = seconds(dt_ns.min(MAX_STEP_NS));
        let allowed = match speed_scale > 0. {
            true => self.rate_scale * speed_scale.min(1.),
            false => 0.,
        };
        if let Some(plan) = &self.retreat {
            // The certificate covers this fixed-base corridor, not a later script target.
            for ((joint, target), rate) in self.joints.iter_mut().zip(plan).zip(&self.rates) {
                *joint = limited(*joint, *target, rate * allowed * dt_s);
            }
            return;
        }
        self.script
            .advance(dt_s, self.rate_scale, allowed, &self.limits);
        let mut targets = if let Some((_, joints)) = &self.target {
            joints.clone()
        } else {
            match &self.yielding {
                Some(yielding) if yielding.tucking => yielding.tuck.clone(),
                _ => self.script.targets(self.joints.len()),
            }
        };
        let before_pose = self.pose;
        if let (Some((goal, _)), Some((indices, walked))) = (&self.target, &self.target_gait)
            && *goal != self.pose
        {
            for (swing, index) in GAIT[..4].iter().zip(indices) {
                targets[*index] = swing.at(*walked * TAU / STRIDE_M);
            }
        }
        self.joints
            .iter_mut()
            .zip(targets)
            .zip(self.ranges.iter().zip(&self.rates))
            .for_each(|((joint, target), ((lower, upper), rate))| {
                let target = (target as f32).clamp(*lower, *upper);
                *joint = limited(*joint, target, rate * allowed * dt_s);
            });
        let base_target = self
            .target
            .as_ref()
            .map(|(p, _)| (f64::from(p.x), f64::from(p.y), f64::from(p.yaw)))
            .or({
                if let Script::Walk { x, y, yaw, .. } = self.script {
                    Some((x, y, yaw))
                } else {
                    None
                }
            });
        if let Some((x, y, yaw)) = base_target {
            let (walk, turn) = (self.limits.base_speed, self.limits.base_turn_rate);
            // Limit the Euclidean displacement, including f32 rounding on both axes.
            let dx = x - f64::from(self.pose.x);
            let dy = y - f64::from(self.pose.y);
            let distance = dx.hypot(dy);
            let budget = walk * allowed * dt_s;
            let previous = self.pose;
            if distance > 0. {
                self.pose.x = limited(self.pose.x, x as f32, budget * dx.abs() / distance);
                self.pose.y = limited(self.pose.y, y as f32, budget * dy.abs() / distance);
            }
            while (f64::from(self.pose.x) - f64::from(previous.x))
                .hypot(f64::from(self.pose.y) - f64::from(previous.y))
                > budget
            {
                self.pose.x = limited(
                    previous.x,
                    self.pose.x,
                    (f64::from(self.pose.x) - f64::from(previous.x))
                        .abs()
                        .next_down()
                        .max(0.),
                );
                self.pose.y = limited(
                    previous.y,
                    self.pose.y,
                    (f64::from(self.pose.y) - f64::from(previous.y))
                        .abs()
                        .next_down()
                        .max(0.),
                );
            }
            self.pose.yaw = limited(self.pose.yaw, yaw as f32, turn * allowed * dt_s);
        }
        if let Some((_, walked)) = &mut self.target_gait {
            *walked += (f64::from(self.pose.x) - f64::from(before_pose.x))
                .hypot(f64::from(self.pose.y) - f64::from(before_pose.y))
                + (f64::from(self.pose.yaw) - f64::from(before_pose.yaw)).abs()
                    * TURN_STRIDE_M_PER_RAD;
        }
    }

    pub fn expire_retreat(&mut self, elapsed_ns: u64) -> bool {
        if elapsed_ns > MAX_STEP_NS && self.retreat.is_some() {
            self.retreat = None;
            true
        } else {
            false
        }
    }

    pub fn laps(&self) -> u32 {
        match self.script {
            Script::Walk { laps, .. } => laps,
            _ => 0,
        }
    }

    /// The joint positions [`HORIZON_MS`] from now if the controller allows full speed.
    pub fn plan(&self) -> Vec<f32> {
        let mut ahead = self.clone();
        ahead.retreat = None;
        (0..PLAN_STEPS).for_each(|_| ahead.step(CONTROL_PERIOD_NS, 1.));
        ahead.joints
    }
}

impl Script {
    /// Moves the script on by `dt_s`. A reach keeps time at `rate_scale` whatever the
    /// controller allows; a walk covers ground only as fast as `allowed`.
    fn advance(&mut self, dt_s: f64, rate_scale: f64, allowed: f64, limits: &Limits) {
        match self {
            Self::Still => {}
            Self::Reach { legs, clock_s } => {
                let cycle_s: f64 = legs.iter().map(|leg| leg.wait_s + leg.move_s).sum();
                *clock_s = (*clock_s + dt_s * rate_scale) % cycle_s;
            }
            Self::Walk {
                x,
                y,
                route,
                laps,
                yaw,
                toward_max,
                turning,
                walked_m,
                ..
            } => {
                if let Some(at) = route {
                    let (gx, gy) = FIGURE8[*at];
                    let (dx, dy) = (gx - *x, gy - *y);
                    let distance = dx.hypot(dy);
                    if distance < ROUTE_EPSILON_M {
                        *at = (*at + 1) % FIGURE8.len();
                        if *at == 0 {
                            *laps += 1;
                        }
                    } else {
                        let goal = dy.atan2(dx);
                        let angle = goal - *yaw;
                        let turn = limits.base_turn_rate * allowed * dt_s;
                        if angle.abs() > ROUTE_EPSILON_RAD {
                            let moved = angle.abs().min(turn);
                            *yaw += moved.copysign(angle);
                            *walked_m += moved * TURN_STRIDE_M_PER_RAD;
                        } else {
                            let moved = distance.min(limits.base_speed * allowed * dt_s);
                            *x += dx / distance * moved;
                            *y += dy / distance * moved;
                            *walked_m += moved;
                        }
                    }
                } else if *turning {
                    let goal = if *toward_max { 0. } else { PI };
                    let step = limits.base_turn_rate * allowed * dt_s;
                    let left = goal - *yaw;
                    *walked_m += left.abs().min(step) * TURN_STRIDE_M_PER_RAD;
                    if left.abs() <= step {
                        *yaw = goal;
                        *turning = false;
                    } else {
                        *yaw += step.copysign(left);
                    }
                } else {
                    let goal = if *toward_max { WALK_X_MAX } else { WALK_X_MIN };
                    let step = limits.base_speed * allowed * dt_s;
                    let left = goal - *x;
                    *walked_m += left.abs().min(step);
                    if left.abs() <= step {
                        *x = goal;
                        *toward_max = !*toward_max;
                        *turning = true;
                    } else {
                        *x += step.copysign(left);
                    }
                }
            }
        }
    }

    /// Where the script wants each of the robot's `count` joints now.
    fn targets(&self, count: usize) -> Vec<f64> {
        match self {
            Self::Still => vec![0.; count],
            Self::Reach { legs, clock_s } => {
                let mut into_leg_s = *clock_s;
                let leg = legs.iter().position(|leg| {
                    let leg_s = leg.wait_s + leg.move_s;
                    let within = into_leg_s < leg_s;
                    if !within {
                        into_leg_s -= leg_s;
                    }
                    within
                });
                // Rounding can leave the clock at the cycle's very end: the last leg, done.
                let leg = leg.unwrap_or(legs.len() - 1);
                let (from, to) = (&legs[leg], &legs[(leg + 1) % legs.len()]);
                let moved = match from.move_s > 0. {
                    true => ((into_leg_s - from.wait_s) / from.move_s).clamp(0., 1.),
                    false => 1.,
                };
                let share = moved * moved * (3. - 2. * moved);
                from.from
                    .iter()
                    .zip(&to.from)
                    .map(|(from, to)| from + (to - from) * share)
                    .collect()
            }
            Self::Walk {
                joints, walked_m, ..
            } => {
                let gait = TAU * walked_m / STRIDE_M;
                let mut targets = vec![0.; count];
                joints
                    .iter()
                    .zip(&GAIT)
                    .for_each(|(joint, swing)| targets[*joint] = swing.at(gait));
                targets
            }
        }
    }

    /// Where along X the script wants the base, for a script that moves it.
    fn base_x(&self) -> Option<f64> {
        match self {
            Self::Walk { x, .. } => Some(*x),
            Self::Still | Self::Reach { .. } => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::PI as PI_F32;

    use super::*;

    const TICK_NS: u64 = 10_000_000;
    const TICKS_PER_SECOND: usize = 100;
    /// Ten minutes of control cycles.
    const LONG_RUN_TICKS: usize = 600 * TICKS_PER_SECOND;

    /// The reBot arm's joints with the limits and velocities of its URDF.
    #[expect(
        clippy::approx_constant,
        reason = "the URDF's own limits, which it gives rounded"
    )]
    const ARM: [(&str, &str, f64, f64, f64); 8] = [
        ("joint1", "revolute", -2.8, 2.8, 50.),
        ("joint2", "revolute", -3.14, 0., 50.),
        ("joint3", "revolute", -3.14, 0., 50.),
        ("joint4", "revolute", -1.87, 1.57, 200.),
        ("joint5", "revolute", -1.57, 1.57, 200.),
        ("joint6", "revolute", -3.14, 3.14, 200.),
        ("finger_left", "prismatic", 0., 0.05, 0.08),
        ("finger_right", "prismatic", -0.05, 0., 0.08),
    ];

    /// The humanoid's joints with the limits and velocities of its URDF.
    #[expect(
        clippy::approx_constant,
        reason = "the URDF's own limits, which it gives rounded"
    )]
    const HUMANOID: [(&str, &str, f64, f64, f64); 23] = [
        ("left_thigh_yaw_joint", "revolute", -1., 0.2, 25.),
        ("left_thigh_roll_joint", "revolute", -0.2, 1., 25.),
        ("left_thigh_pitch_joint", "revolute", -2.094, 0.7854, 25.),
        ("left_knee_joint", "revolute", -0.2, 2.5, 25.),
        ("left_ankle_pitch_joint", "revolute", -0.6, 0.6, 8.),
        ("left_ankle_roll_joint", "revolute", -0.5, 0.5, 8.),
        ("right_thigh_yaw_joint", "revolute", -0.2, 1., 25.),
        ("right_thigh_roll_joint", "revolute", -1., 0.2, 25.),
        ("right_thigh_pitch_joint", "revolute", -2.094, 0.7854, 25.),
        ("right_knee_joint", "revolute", -0.2, 2.5, 25.),
        ("right_ankle_pitch_joint", "revolute", -0.6, 0.6, 8.),
        ("right_ankle_roll_joint", "revolute", -0.5, 0.5, 8.),
        ("torso_joint", "revolute", -3.14, 3.14, 25.),
        ("left_arm_pitch_joint", "revolute", -3.14, 1.57, 8.),
        ("left_arm_roll_joint", "revolute", -0.25, 3.14, 8.),
        ("left_arm_yaw_joint", "revolute", -1.57, 1.57, 8.),
        ("left_elbow_pitch_joint", "revolute", -0.6, 1.57, 8.),
        ("left_elbow_yaw_joint", "revolute", -1.57, 1.57, 8.),
        ("right_arm_pitch_joint", "revolute", -3.14, 1.57, 8.),
        ("right_arm_roll_joint", "revolute", -3.14, 0.25, 8.),
        ("right_arm_yaw_joint", "revolute", -1.57, 1.57, 8.),
        ("right_elbow_pitch_joint", "revolute", -0.6, 1.57, 8.),
        ("right_elbow_yaw_joint", "revolute", -1.57, 1.57, 8.),
    ];

    /// A chain of links joined by `joints`, each given as name, type, lower and upper limit and
    /// velocity limit.
    fn chain(joints: &[(&str, &str, f64, f64, f64)]) -> Tree {
        let links = (0..=joints.len())
            .map(|link| format!(r#"<link name="link{link}"/>"#))
            .collect::<String>();
        let joints = joints
            .iter()
            .enumerate()
            .map(|(parent, (name, kind, lower, upper, velocity))| {
                format!(
                    r#"<joint name="{name}" type="{kind}">
                         <parent link="link{parent}"/> <child link="link{}"/>
                         <axis xyz="0 0 1"/>
                         <limit lower="{lower}" upper="{upper}" velocity="{velocity}"/>
                       </joint>"#,
                    parent + 1
                )
            })
            .collect::<String>();
        Tree::from_urdf(&format!(r#"<robot name="chain">{links}{joints}</robot>"#))
            .expect("the test's URDF is well formed")
    }

    const ARM_BASE: Pose = Pose {
        x: -1.7,
        y: 0.,
        yaw: 0.,
    };
    const WALK_START: Pose = Pose {
        x: -2.5,
        y: -0.8,
        yaw: 0.,
    };

    fn arm(seed: u32, rate_scale: f64) -> Motion {
        Motion::new(
            Model::RebotArm,
            &chain(&ARM),
            ARM_BASE,
            "reach",
            seed,
            rate_scale,
        )
        .expect("the arm has the reach script's joints")
    }

    fn walker(rate_scale: f64) -> Motion {
        Motion::new(
            Model::Rpo,
            &chain(&HUMANOID),
            WALK_START,
            "walk",
            0,
            rate_scale,
        )
        .expect("the humanoid has the walk script's joints")
    }

    /// A speed scale that visits full speed, a stop, and values between, beyond and not numbers.
    fn uneven_scale(tick: usize) -> f64 {
        const SCALES: [f64; 9] = [1., 1., 0.3, 0., 2., 0.75, f64::NAN, -1., f64::INFINITY];
        SCALES[tick / (3 * TICKS_PER_SECOND) % SCALES.len()]
    }

    /// The time since the last step: one period, up to 2 ms late, as late wake-ups give, and
    /// now and then none, the least there is, or a stall.
    fn uneven_step_ns(tick: usize) -> u64 {
        const LATE_NS: u64 = 1_000_000;
        const ODD_EVERY: usize = 997;
        const ODD_STEPS_NS: [u64; 4] = [0, 1, 250_000_000, 3_000_000_000];
        match tick % ODD_EVERY {
            0 => ODD_STEPS_NS[tick / ODD_EVERY % ODD_STEPS_NS.len()],
            _ => TICK_NS + (tick % 3) as u64 * LATE_NS,
        }
    }

    /// How far `p ± cap × t` can be from exact over a long run, by rounding, in radians or metres.
    const LONG_RUN_ROUNDING: f64 = 1e-9;
    /// How often the long run checks the plan, in ticks.
    const PLAN_EVERY: usize = 7;

    /// Steps `motion` through a long run and returns each step's pose. After every step it
    /// asserts that each joint is inside its limits and moved no more than its cap allows in
    /// the step's time, and that the base kept to its caps; that a robot not allowed to move did
    /// not; and that no joint has moved further than its cap allows over any stretch of the run.
    /// Every few steps it asserts that the plan is a pose the robot can take, within the horizon
    /// at its caps.
    fn long_run(mut motion: Motion, tree: &Tree) -> Vec<Pose> {
        let caps = motion.rate_caps();
        let ranges = tree
            .moving_joints()
            .iter()
            .map(|(_, motion)| motion.limits_as_f32())
            .collect::<Vec<_>>();
        let walk_cap = motion.limits.base_speed * motion.rate_scale;
        let turn_cap = motion.limits.base_turn_rate * motion.rate_scale;
        let horizon_s = Duration::from_millis(HORIZON_MS.into()).as_secs_f64();
        let mut elapsed_s = 0.;
        // The least of `p − cap × t` and the most of `p + cap × t` so far, for each joint.
        let mut extremes = motion
            .joints()
            .iter()
            .map(|joint| (f64::from(*joint), f64::from(*joint)))
            .collect::<Vec<_>>();
        (0..LONG_RUN_TICKS)
            .map(|tick| {
                let (dt_ns, scale) = (uneven_step_ns(tick), uneven_scale(tick));
                let (joints_before, pose_before) = (motion.joints().to_vec(), motion.pose());
                motion.step(dt_ns, scale);
                elapsed_s += seconds(dt_ns);
                let moved_s = seconds(dt_ns.min(MAX_STEP_NS));
                // Not more than none, or not a number.
                if scale.partial_cmp(&0.) != Some(std::cmp::Ordering::Greater) {
                    assert_eq!(motion.joints(), joints_before, "at tick {tick}");
                    assert_eq!(motion.pose(), pose_before, "at tick {tick}");
                }
                let joints = motion.joints().iter().zip(&joints_before);
                joints
                    .zip(caps.iter().zip(&ranges))
                    .zip(&mut extremes)
                    .enumerate()
                    .for_each(|(at, (((now, before), (cap, range)), (falling, rising)))| {
                        let now = f64::from(*now);
                        let step = (now - f64::from(*before)).abs();
                        assert!(
                            step <= cap * moved_s,
                            "joint {at} moved {step} in {dt_ns} ns at tick {tick}"
                        );
                        let (lower, upper) = (f64::from(range.0), f64::from(range.1));
                        assert!(
                            (lower..=upper).contains(&now),
                            "joint {at} is at {now} at tick {tick}"
                        );
                        let (down, up) = (now - cap * elapsed_s, now + cap * elapsed_s);
                        assert!(down <= *falling + LONG_RUN_ROUNDING, "joint {at} at {tick}");
                        assert!(up >= *rising - LONG_RUN_ROUNDING, "joint {at} at {tick}");
                        *falling = falling.min(down);
                        *rising = rising.max(up);
                    });
                let pose = motion.pose();
                let walked = (f64::from(pose.x) - f64::from(pose_before.x))
                    .hypot(f64::from(pose.y) - f64::from(pose_before.y));
                let turned = (f64::from(pose.yaw) - f64::from(pose_before.yaw)).abs();
                assert!(
                    walked <= walk_cap * moved_s,
                    "walked {walked} at tick {tick}"
                );
                assert!(
                    turned <= turn_cap * moved_s,
                    "turned {turned} at tick {tick}"
                );
                if tick % PLAN_EVERY == 0 {
                    let plan = motion.plan();
                    tree.check_positions(&plan)
                        .expect("the plan keeps every joint inside its limits");
                    plan.iter().zip(motion.joints()).zip(&caps).for_each(
                        |((planned, now), cap)| {
                            let ahead = (f64::from(*planned) - f64::from(*now)).abs();
                            assert!(
                                ahead <= cap * horizon_s + LONG_RUN_ROUNDING,
                                "plans {ahead} ahead at tick {tick}"
                            );
                        },
                    );
                }
                pose
            })
            .collect()
    }

    #[test]
    fn yield_requires_near_time_and_exact_hold_and_gap_boundaries() {
        let mut motion = arm(0, 1.);
        motion
            .enable_yield(&chain(&ARM), CELL_A_YIELD_GAP_M)
            .expect("arm joints exist");
        let gap = |gap_m| Answer::Measured {
            gap_m,
            neighbour: 10,
            neighbour_age_ns: 40_000_000,
            retreat_gain_m: 0.,
            watched_pose: Some(Pose {
                x: ARM_BASE.x + CELL_HALF_SPACING_M * ARM_BASE.yaw.cos(),
                y: ARM_BASE.y + if gap_m > CELL_A_YIELD_GAP_M { 1. } else { -1. },
                yaw: 0.,
            }),
        };
        let near = gap(CELL_A_YIELD_GAP_M.next_down());
        assert!(!motion.observe(0, near));
        assert!(!motion.observe(
            YIELD_NEAR_NS - 1,
            gap((CELL_A_YIELD_GAP_M + YIELD_RELEASE_EXTRA_M).next_up())
        ));
        let started = YIELD_NEAR_NS;
        assert!(!motion.observe(started, near));
        assert!(!motion.observe(started + YIELD_NEAR_NS - 1, near));
        let tucked_at = started + YIELD_NEAR_NS;
        assert!(motion.observe(tucked_at, near));
        let before = motion.joints().to_vec();
        motion.step(TICK_NS, 0.);
        assert_eq!(before, motion.joints());
        let release_gap = CELL_A_YIELD_GAP_M + YIELD_RELEASE_EXTRA_M;
        assert!(!motion.observe(
            tucked_at + YIELD_MIN_HOLD_NS - 1,
            gap(release_gap.next_up())
        ));
        let release_at = tucked_at + YIELD_MIN_HOLD_NS;
        assert!(!motion.observe(release_at, Answer::Untrusted { neighbour: 10 }));
        assert!(!motion.observe(release_at, gap(release_gap)));
        assert!(motion.observe(release_at, gap(release_gap.next_up())));
        assert!(!motion.tucking());
        assert!(!motion.observe(release_at + 1, near));
        assert!(!motion.tucking());
    }

    #[test]
    fn yield_ignores_other_route_legs_and_waits_for_passage_to_resume() {
        let mut motion = arm(0, 1.);
        motion
            .enable_yield(&chain(&ARM), CELL_B_YIELD_GAP_M)
            .expect("arm joints");
        let centre = ARM_BASE.x + CELL_HALF_SPACING_M * ARM_BASE.yaw.cos();
        let observed = |x, y, gap_m| Answer::Measured {
            gap_m,
            neighbour: 10,
            neighbour_age_ns: 20_000_000,
            retreat_gain_m: 0.,
            watched_pose: Some(Pose { x, y, yaw: 0. }),
        };
        let approach = observed(centre, ARM_BASE.y - 1., CELL_B_YIELD_GAP_M.next_down());
        for answer in [
            observed(centre + 2. * APPROACH_HALF_WIDTH_M, ARM_BASE.y - 1., 0.),
            observed(centre, ARM_BASE.y + 1., 0.),
        ] {
            assert!(!motion.observe(0, answer));
            assert!(!motion.observe(YIELD_NEAR_NS, answer));
            assert!(!motion.tucking());
        }
        assert!(!motion.observe(YIELD_NEAR_NS, approach));
        // Small gap growth does not reset the near timer.
        assert!(motion.observe(
            2 * YIELD_NEAR_NS,
            observed(
                centre,
                ARM_BASE.y - 1.,
                CELL_B_YIELD_GAP_M + YIELD_RELEASE_EXTRA_M
            )
        ));
        let release_at = 2 * YIELD_NEAR_NS + YIELD_MIN_HOLD_NS;
        let clear = (CELL_B_YIELD_GAP_M + YIELD_RELEASE_EXTRA_M).next_up();
        assert!(!motion.observe(release_at, observed(centre, ARM_BASE.y - 1., clear)));
        assert!(motion.observe(release_at, observed(centre, ARM_BASE.y + 1., clear)));
        assert!(!motion.observe(
            release_at + YIELD_NEAR_NS,
            observed(centre, ARM_BASE.y + 1., 0.)
        ));
        assert!(!motion.tucking());
    }

    #[test]
    fn walker_restart_is_conservative_and_arms_cannot_enable_it() {
        let mut walker = Motion::new(
            Model::Rpo,
            &chain(&HUMANOID),
            Pose {
                x: 0.,
                y: 0.,
                yaw: 0.,
            },
            "figure8",
            0,
            1.,
        )
        .expect("walker");
        let gap = |gap_m| Answer::Measured {
            gap_m,
            neighbour: 1,
            neighbour_age_ns: 0,
            retreat_gain_m: 0.,
            watched_pose: None,
        };
        let partial = gap((MARGIN_M + SLOW_DOWN_M) / 2.);
        walker
            .set_restart_gap(SLOW_DOWN_M)
            .expect("valid restart gap");
        assert_eq!(walker.speed_scale(partial), speed_scale(partial));
        assert_eq!(walker.speed_scale(gap(MARGIN_M)), 0.);
        assert_eq!(walker.speed_scale(partial), 0.);
        assert_eq!(walker.speed_scale(gap(SLOW_DOWN_M.next_down())), 0.);
        assert_eq!(walker.speed_scale(Answer::Untrusted { neighbour: 1 }), 0.);
        assert_eq!(walker.speed_scale(gap(SLOW_DOWN_M)), 1.);
        assert_eq!(walker.speed_scale(partial), speed_scale(partial));
        assert_eq!(walker.speed_scale(gap(f32::NAN)), 0.);
        assert_eq!(walker.speed_scale(Answer::NoNeighbours), 1.);
        for invalid in [f32::NAN, f32::INFINITY, SLOW_DOWN_M.next_down()] {
            assert!(walker.set_restart_gap(invalid).is_err());
        }
        let mut arm = arm(0, 1.);
        assert!(arm.set_restart_gap(SLOW_DOWN_M).is_err());
        assert_eq!(arm.speed_scale(gap(MARGIN_M)), 0.);
        assert_eq!(arm.speed_scale(partial), speed_scale(partial));
    }

    #[test]
    fn extra_standoff_only_reduces_ordinary_permission() {
        let mut motion = arm(0, 1.);
        for invalid in [f32::NAN, f32::INFINITY, -1., MARGIN_M.next_down()] {
            assert!(motion.set_stop_gap(invalid).is_err());
        }
        motion.set_stop_gap(0.15).unwrap();
        for gap_m in [-1., 0., 0.05, 0.1, 0.15, 0.2, 0.25, 1.] {
            let answer = Answer::Measured {
                gap_m,
                neighbour: 10,
                neighbour_age_ns: 0,
                retreat_gain_m: 0.,
                watched_pose: None,
            };
            let scale = motion.speed_scale(answer);
            assert!(scale <= speed_scale(answer));
            if gap_m <= 0.15 {
                assert_eq!(scale, 0.);
            }
        }
    }

    #[test]
    fn retreat_releases_restart_hysteresis_and_speed_increases_with_gain() {
        let mut walker = Motion::new(
            Model::Rpo,
            &chain(&HUMANOID),
            Pose {
                x: 0.,
                y: 0.,
                yaw: 0.,
            },
            "figure8",
            0,
            1.,
        )
        .expect("valid retreat controller fixture");
        walker
            .set_restart_gap(SLOW_DOWN_M)
            .expect("valid retreat controller fixture");
        let answer = |gain| Answer::Measured {
            gap_m: 0.024,
            retreat_gain_m: gain,
            neighbour: 3,
            neighbour_age_ns: 22_000_000,
            watched_pose: None,
        };
        assert_eq!(walker.speed_scale(answer(0.)), 0.);
        let slow = walker.speed_scale(answer(0.001));
        let faster = walker.speed_scale(answer(0.01));
        assert!(slow > 0. && faster > slow && faster <= 1.);
        assert_eq!(walker.speed_scale(answer(1.)), 1.);
        assert_eq!(walker.speed_scale(Answer::Untrusted { neighbour: 3 }), 0.);
    }

    #[test]
    fn figure_eight_completes_laps_with_exact_planar_caps() {
        let mut motion = Motion::new(
            Model::Rpo,
            &chain(&HUMANOID),
            Pose {
                x: 0.,
                y: 0.,
                yaw: 0.,
            },
            "figure8",
            0,
            1.,
        )
        .expect("figure-eight joints exist");
        let mut limits = [f32::INFINITY, f32::NEG_INFINITY];
        const RUN_TICKS: u64 = 20_000;
        const HOLD_EVERY_TICKS: u64 = 37;
        let caps = Limits::of(Model::Rpo);
        for tick in 0..RUN_TICKS {
            let previous = motion.pose();
            let scale = if tick % HOLD_EVERY_TICKS == 0 { 0. } else { 1. };
            motion.step(TICK_NS, scale);
            let pose = motion.pose();
            assert!(
                (f64::from(pose.x) - f64::from(previous.x))
                    .hypot(f64::from(pose.y) - f64::from(previous.y))
                    <= caps.base_speed * seconds(TICK_NS) * scale
            );
            assert!(
                (f64::from(pose.yaw) - f64::from(previous.yaw)).abs()
                    <= caps.base_turn_rate * seconds(TICK_NS) * scale
            );
            limits[0] = limits[0].min(pose.y);
            limits[1] = limits[1].max(pose.y);
        }
        assert_eq!(motion.laps(), 3);
        assert_eq!(limits, [-1.8, 2.5]);
    }

    #[test]
    fn limited_value_reaches_a_target_within_the_step_and_stops_short_of_one_beyond() {
        assert_eq!(limited(1., 1.25, 0.25), 1.25);
        assert_eq!(limited(1., 2., 0.25), 1.25);
        assert_eq!(limited(1., -2., 0.25), 0.75);
        assert_eq!(limited(1., 2., 0.), 1.);
    }

    #[test]
    fn limited_value_never_rounds_past_the_step() {
        // Nine tenths of the step between `f32`s at 1: the nearest `f32` to the sum is a whole
        // step away, which is too far.
        let max_step = 0.9 * f64::from(f32::EPSILON);
        assert_eq!(limited(1., 2., max_step), 1.);
        assert_eq!(limited(-1., -2., max_step), -1.);
        // Going down from 1 the steps are half the size, and one of them is within.
        assert_eq!(limited(1., 0., max_step), 1_f32.next_down());
    }

    #[test]
    fn limited_values_never_differ_by_more_than_the_rate_allows() {
        const RATE: f64 = 1.;
        let max_step = RATE * seconds(TICK_NS);
        let targets = (0..2_000).map(|tick| (tick as f32 * 0.37).sin() * 3.);
        targets.fold(0.1_f32, |previous, target| {
            let next = limited(previous, target, max_step);
            let step = (f64::from(next) - f64::from(previous)).abs();
            assert!(step <= max_step, "{previous} to {next} toward {target}");
            next
        });
    }

    #[test]
    fn speed_scale_ramps_from_the_margin_to_the_slow_down_distance() {
        // (0.1 − 0.05) / (0.15 − 0.05), with the nearest `f32`s to those, in `f64`.
        const JUST_UNDER_HALF: f64 = 0.49999998137354945;
        let measured = |gap_m| Answer::Measured {
            gap_m,
            neighbour: 2,
            neighbour_age_ns: 0,
            retreat_gain_m: 0.,
            watched_pose: None,
        };
        for (clearance, scale) in [
            (Answer::NoNeighbours, 1.),
            (Answer::Untrusted { neighbour: 2 }, 0.),
            (measured(1.), 1.),
            (measured(SLOW_DOWN_M), 1.),
            (measured(0.1), JUST_UNDER_HALF),
            (measured(MARGIN_M), 0.),
            (measured(-0.3), 0.),
            (measured(f32::NEG_INFINITY), 0.),
            (measured(f32::NAN), 0.),
        ] {
            assert_eq!(speed_scale(clearance), scale, "{clearance:?}");
        }
    }

    #[test]
    fn arm_stays_inside_its_limits_and_rate_caps_over_a_long_run() {
        for (seed, rate_scale) in [(0, 1.), (3, 0.5)] {
            long_run(arm(seed, rate_scale), &chain(&ARM));
        }
    }

    #[test]
    fn arm_caps_are_the_controller_rate_for_turning_joints_and_the_urdf_rate_for_fingers() {
        assert_eq!(
            arm(0, 0.5).rate_caps(),
            [0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.04, 0.04]
        );
    }

    #[test]
    fn arm_allowed_full_speed_keeps_up_with_its_script() {
        let mut motion = arm(0, 1.);
        let pick = REACH[0].positions().map(|position| position as f32);
        let place = REACH[2].positions().map(|position| position as f32);
        assert_eq!(motion.joints(), pick);
        // The slowest joint of the carry is joint1: 2 rad at 0.8 rad/s peak takes 3.75 s, after
        // 0.5 s waiting, 0.8203125 s closing the fingers and 0.2 s more waiting: 5.27 s.
        const AT_PLACE_TICK: usize = 540;
        (0..AT_PLACE_TICK).for_each(|_| motion.step(TICK_NS, 1.));
        assert_eq!(motion.joints(), place);
    }

    #[test]
    fn arm_held_back_stays_where_it_is_then_catches_up_at_its_cap() {
        let mut motion = arm(0, 1.);
        let start = motion.joints().to_vec();
        (0..2 * TICKS_PER_SECOND).for_each(|_| motion.step(TICK_NS, 0.));
        assert_eq!(motion.joints(), start);
        // Two seconds in, the script's joint1 is 0.09 rad on its way, far more than one step.
        motion.step(TICK_NS, 1.);
        let joint1_step = f64::from(start[0]) - f64::from(motion.joints()[0]);
        assert_eq!(joint1_step, f64::from(2_f32) - f64::from(1.99_f32));
    }

    #[test]
    fn arms_with_different_seeds_take_different_times_over_a_cycle() {
        let cycle_s = |motion: &Motion| match &motion.script {
            Script::Reach { legs, .. } => {
                legs.iter().map(|leg| leg.wait_s + leg.move_s).sum::<f64>()
            }
            Script::Still | Script::Walk { .. } => panic!("an arm reaches"),
        };
        assert_eq!(cycle_s(&arm(1, 1.)) - cycle_s(&arm(0, 1.)), SEED_WAIT_S);
    }

    #[test]
    fn plan_is_where_full_speed_takes_the_joints_over_the_horizon() {
        let mut motion = arm(0, 1.);
        (0..150).for_each(|_| motion.step(TICK_NS, 0.2));
        let mut ahead = motion.clone();
        (0..20).for_each(|_| ahead.step(TICK_NS, 1.));
        assert_eq!(motion.plan(), ahead.joints());
        assert_ne!(motion.plan(), motion.joints());
    }

    #[test]
    fn humanoid_stays_inside_its_limits_and_caps_and_walks_end_to_end() {
        for rate_scale in [1., 0.5] {
            let poses = long_run(walker(rate_scale), &chain(&HUMANOID));
            poses.iter().enumerate().for_each(|(tick, pose)| {
                assert_eq!(pose.y, WALK_START.y, "at tick {tick}");
                assert!(
                    (WALK_X_MIN..=WALK_X_MAX).contains(&f64::from(pose.x)),
                    "x {} at tick {tick}",
                    pose.x
                );
                assert!((0. ..=PI_F32).contains(&pose.yaw), "yaw {}", pose.yaw);
            });
            let turned_round_at = |x: f64, yaw: f32| {
                poses
                    .iter()
                    .any(|pose| f64::from(pose.x) == x && pose.yaw == yaw)
            };
            assert!(turned_round_at(WALK_X_MAX, PI_F32), "at {rate_scale}");
            assert!(turned_round_at(WALK_X_MIN, 0.), "at {rate_scale}");
        }
    }

    #[test]
    fn humanoid_held_mid_walk_or_mid_turn_stands_still_then_moves_on_within_its_caps() {
        // Half way along, then a quarter of the way round at the far end.
        const MID_WALK_TICKS: usize = 500;
        const MID_TURN_TICKS: usize = 578;
        let mut motion = walker(1.);
        for (ticks, turning) in [(MID_WALK_TICKS, false), (MID_TURN_TICKS, true)] {
            (0..ticks).for_each(|_| motion.step(TICK_NS, 1.));
            assert!(
                matches!(motion.script, Script::Walk { turning: now, .. } if now == turning),
                "turning {turning}"
            );
            let (pose, joints) = (motion.pose(), motion.joints().to_vec());
            (0..TICKS_PER_SECOND).for_each(|_| motion.step(TICK_NS, 0.));
            assert_eq!(motion.pose(), pose);
            assert_eq!(motion.joints(), joints);
            motion.step(TICK_NS, 1.);
            let now = motion.pose();
            let walked = (f64::from(now.x) - f64::from(pose.x)).abs();
            let turned = (f64::from(now.yaw) - f64::from(pose.yaw)).abs();
            let caps = (motion.limits.base_speed, motion.limits.base_turn_rate);
            assert!(walked <= caps.0 * seconds(TICK_NS), "walked {walked}");
            assert!(turned <= caps.1 * seconds(TICK_NS), "turned {turned}");
            assert_ne!((now, motion.joints()), (pose, joints.as_slice()));
        }
    }

    #[test]
    fn a_stall_moves_the_robot_no_further_than_the_longest_step() {
        const STALL_NS: u64 = 3_000_000_000;
        let (mut stalled, mut longest) = (arm(0, 1.), arm(0, 1.));
        (0..2 * TICKS_PER_SECOND).for_each(|_| {
            stalled.step(TICK_NS, 0.);
            longest.step(TICK_NS, 0.);
        });
        stalled.step(STALL_NS, 1.);
        longest.step(MAX_STEP_NS, 1.);
        assert_eq!(stalled.joints(), longest.joints());
    }

    #[test]
    fn a_walk_cannot_start_off_the_walk() {
        let beyond = Pose {
            x: WALK_X_MAX as f32 + 0.5,
            ..WALK_START
        };
        let refused = Motion::new(Model::Rpo, &chain(&HUMANOID), beyond, "walk", 0, 1.);
        assert!(
            matches!(refused, Err(MotionError::OffTheWalk(x)) if x == beyond.x),
            "{refused:?}"
        );
    }

    #[test]
    fn a_neighbour_whose_age_saturates_stops_the_robot() {
        use crate::clock::Exchange;
        use crate::twin::Neighbours;
        use crate::twin::Received;
        const OWN: u32 = 1;
        const OTHER: u32 = 2;
        let shape = crate::bounds::Shape::load_urdf(
            Model::RebotArm,
            std::path::Path::new(crate::bounds::ARM_URDF_PATH),
        )
        .expect("arm model");
        let geometry = std::sync::Arc::new(
            shape
                .positioned(
                    Pose {
                        x: 0.,
                        y: 0.,
                        yaw: 0.,
                    },
                    &vec![0.; shape.tree().joint_count()],
                )
                .expect("arm pose"),
        );
        let own = shape
            .positioned(
                Pose {
                    x: 10.,
                    y: 0.,
                    yaw: 0.,
                },
                &vec![0.; shape.tree().joint_count()],
            )
            .expect("own pose");
        let mut table = Neighbours::new(OWN);
        table.ping(OTHER, 0);
        table.pong(
            OTHER,
            Exchange {
                ping_sent_ns: 0,
                ping_received_ns: 0,
                pong_sent_ns: 0,
                pong_received_ns: 0,
            },
        );
        table.state(Received {
            geometry: Some(geometry.clone()),
            cell: 0,
            robot: OTHER,
            seq: 1,
            sent_ns: 0,
            received_ns: 0,
        });
        assert_eq!(
            speed_scale(table.snapshot(0).robot_clearance(OWN, Some(&own))),
            1.
        );
        let answer = table.snapshot(u64::MAX).robot_clearance(OWN, Some(&own));
        assert_eq!(speed_scale(answer), 0., "{answer:?}");
    }

    #[test]
    fn humanoid_held_back_stands_still() {
        // A sixty-fourth of a second, in which the walking speed covers a distance that is
        // exact in binary.
        const BINARY_TICK_NS: u64 = 15_625_000;
        let mut motion = walker(1.);
        (0..64).for_each(|_| motion.step(BINARY_TICK_NS, 1.));
        let (pose, joints) = (motion.pose(), motion.joints().to_vec());
        assert_eq!(pose.x, -2.);
        (0..TICKS_PER_SECOND).for_each(|_| motion.step(TICK_NS, 0.));
        assert_eq!(motion.pose(), pose);
        assert_eq!(motion.joints(), joints);
    }

    #[test]
    fn still_robot_rests_at_zero_or_the_nearest_limit() {
        let mut motion = Motion::new(Model::RebotArm, &chain(&ARM), ARM_BASE, "still", 0, 1.)
            .expect("any robot can stay still");
        motion.step(TICK_NS, 1.);
        assert_eq!(motion.joints(), [0.; 8]);
        assert_eq!(motion.pose(), ARM_BASE);
    }

    #[test]
    fn scripts_for_another_robot_unknown_scripts_and_bad_rate_scales_are_refused() {
        let new = |script, rate_scale| {
            Motion::new(
                Model::RebotArm,
                &chain(&ARM),
                ARM_BASE,
                script,
                0,
                rate_scale,
            )
        };
        assert!(matches!(
            new("walk", 1.),
            Err(MotionError::NoJoint {
                script: "walk",
                joint: "left_thigh_pitch_joint"
            })
        ));
        assert!(matches!(
            new("dance", 1.),
            Err(MotionError::UnknownScript(script)) if script == "dance"
        ));
        for bad in [-0.1, 1.5, f64::NAN] {
            assert!(matches!(
                new("reach", bad),
                Err(MotionError::BadRateScale(_))
            ));
        }
    }

    #[test]
    #[ignore = "reads the robot models, which scripts/fetch-models downloads"]
    fn real_models_have_the_joints_the_scripts_move() {
        for (model, urdf, script) in [
            (
                Model::RebotArm,
                "models/rebot_arm/urdf/ReBot_Arm_DM.urdf",
                "reach",
            ),
            (Model::Rpo, "models/rpo/urdf/rpo.urdf", "walk"),
        ] {
            let urdf = std::fs::read_to_string(urdf).expect("scripts/fetch-models has been run");
            let tree = Tree::from_urdf(&urdf).expect("the model's URDF is well formed");
            let mut motion = Motion::new(model, &tree, WALK_START, script, 0, 1.)
                .expect("the model has the script's joints");
            (0..LONG_RUN_TICKS).for_each(|tick| {
                motion.step(TICK_NS, uneven_scale(tick));
                tree.check_positions(motion.joints())
                    .expect("the script keeps every joint inside its limits");
            });
        }
    }
}
