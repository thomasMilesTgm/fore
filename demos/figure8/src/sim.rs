//! Robots simulated inside the bridge, for a viewer with no QNX nodes behind it.
//!
//! It produces the events the network would: each robot's ground truth, the twin it publishes
//! using the same golf model as a twin daemon, and each robot's view of its
//! neighbors, after a made-up network delay and the injected delay. Time is the caller's: the
//! same seed and the same calls give the same events.

use std::collections::BTreeMap;
use std::f64::consts::PI;
use std::f64::consts::TAU;
use std::ops::RangeInclusive;
use std::time::Duration;

use fore::bridge::Event;
use fore::bridge::scene::Scene;
use fore::cells;
use fore::cells::Membership;
use fore::clock::Exchange;
use fore::joints::KinematicsError;
use fore::joints::Tree;
use fore::twin::Neighbours;
use fore::wire::Model;
use fore::wire::Pose;
use fore::wire::State;

/// Ground truth is produced this often: 100 times a second.
pub const TICK_NS: u64 = 10_000_000;
/// A twin is published every second tick: 50 times a second.
const TICKS_PER_STATE: u64 = 2;
/// A view is produced every second tick: 50 times a second.
const TICKS_PER_VIEW: u64 = 2;
/// Each pair of robots measures its delay once a second.
const TICKS_PER_PING: u64 = 100;
/// One way, between two robots on the cell's wired network.
const WIRED_DELAY_NS: RangeInclusive<u64> = 200_000..=600_000;
/// One way, where either robot is on the slower wireless link.
const WIRELESS_DELAY_NS: RangeInclusive<u64> = 4_000_000..=12_000_000;
// Stress ages span the QNX observations, with one percent of frames another 60 ms late.
const STRESS_DELAY_NS: RangeInclusive<u64> = 0..=20_000_000;
const STRESS_LATE_EVERY: u64 = 100;
const STRESS_LATE_NS: u64 = 60_000_000;
/// How many times too fast a faulty robot's controller runs its motion.
pub const FAULT_SPEED_UP: f64 = 8.;

use fore::time::NANOSECONDS_PER_SECOND;
const LEAVE_REPEATS: u8 = 5;
const DEMO_HUMANOID_ID: u32 = 10;
const DEMO_STARTUP_TICKS: u64 = 100_000_000 / TICK_NS;

#[derive(Debug, thiserror::Error)]
pub enum SimError {
    #[error(transparent)]
    Task(#[from] anyhow::Error),
    #[error("fixed robots {a} and {b} in different cells have reach clearance {clearance:.6} m")]
    FixedOverlap { a: u32, b: u32, clearance: f64 },
    #[error("robot {0} is not in the scene")]
    NoRobot(u32),
    #[error(transparent)]
    Controller(#[from] crate::motion::MotionError),
    #[error(transparent)]
    Bounds(#[from] fore::twin::TwinError),
    #[error("the scene has no geometry for robot {0}'s model")]
    NoGeometry(u32),
    #[error("the motion for robot {robot} names joint `{joint}`, which its model does not have")]
    NoJoint { robot: u32, joint: &'static str },
    #[error("robot {robot}'s motion leaves what its model allows")]
    Motion { robot: u32, source: KinematicsError },
}

/// One joint swinging about a centre: `centre + amplitude × sin(rate × t + phase)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wave {
    /// The joint's place in the model's joint order.
    pub joint: usize,
    pub centre: f64,
    pub amplitude: f64,
    /// In radians of phase per second. The joint's top speed is `amplitude × rate`.
    pub rate: f64,
    pub phase: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Base {
    Fixed(Pose),
    /// Walks along X from `from_x` to `to_x` at `speed`, turns about at `turn_rate`, walks
    /// back, and turns again.
    Patrol {
        from_x: f64,
        to_x: f64,
        y: f64,
        speed: f64,
        turn_rate: f64,
    },
}

impl Base {
    /// The pose `seconds` into the motion, and which way along X the robot is heading: 1 or −1.
    fn at(&self, seconds: f64) -> (Pose, f64) {
        match *self {
            Self::Fixed(pose) => (pose, 1.),
            Self::Patrol {
                from_x,
                to_x,
                y,
                speed,
                turn_rate,
            } => {
                let walk = (to_x - from_x) / speed;
                let turn = PI / turn_rate;
                let into_lap = seconds.rem_euclid(2. * (walk + turn));
                let (x, yaw, heading) = if into_lap < walk {
                    (from_x + speed * into_lap, 0., 1.)
                } else if into_lap < walk + turn {
                    (to_x, turn_rate * (into_lap - walk), -1.)
                } else if into_lap < 2. * walk + turn {
                    (to_x - speed * (into_lap - walk - turn), PI, -1.)
                } else {
                    let turned = turn_rate * (into_lap - 2. * walk - turn);
                    (from_x, (PI + turned).rem_euclid(TAU), 1.)
                };
                let pose = Pose {
                    x: x as f32,
                    y: y as f32,
                    yaw: yaw as f32,
                };
                (pose, heading)
            }
        }
    }
}

/// How one simulated robot moves. Joints with no wave stay at zero.
#[derive(Clone, Debug, PartialEq)]
pub struct Script {
    pub base: Base,
    pub waves: Vec<Wave>,
    /// How many times faster than written the motion runs. Above one it can break the model's
    /// speed caps, which is the fault the claim check exists to catch.
    pub speed_up: f64,
    /// Whether the robot is on the slower wireless link.
    pub wireless: bool,
}

impl Script {
    /// A reBot arm at `pose`, reaching and turning within 1 rad/s at every joint.
    pub fn arm(robot: u32, tree: &Tree, pose: Pose, phase: f64) -> Result<Self, SimError> {
        const WAVES: [(&str, f64, f64, f64); 8] = [
            ("joint1", 0., 0.9, 0.45),
            ("joint2", -1., 0.45, 0.6),
            ("joint3", -1.5, 0.5, 0.8),
            ("joint4", 0., 0.5, 0.7),
            ("joint5", 0., 0.6, 0.9),
            ("joint6", 0., 1.2, 0.5),
            ("finger_left", 0.02, 0.02, 1.3),
            ("finger_right", -0.02, -0.02, 1.3),
        ];
        let waves = WAVES.iter().enumerate().map(|(at, wave)| {
            let (joint, centre, amplitude, rate) = *wave;
            // The fingers open and close together; every other joint has its own timing.
            let offset = match joint.starts_with("finger") {
                true => 0.,
                false => at as f64,
            };
            Ok(Wave {
                joint: joint_index(robot, tree, joint)?,
                centre,
                amplitude,
                rate,
                phase: phase + offset,
            })
        });
        Ok(Self {
            base: Base::Fixed(pose),
            waves: waves.collect::<Result<_, SimError>>()?,
            speed_up: 1.,
            wireless: false,
        })
    }

    /// The humanoid walking the aisle in front of the cells, within 3 rad/s at every joint,
    /// 0.5 m/s and 1 rad/s of turning. It is kinematic playback: nothing balances.
    pub fn humanoid(robot: u32, tree: &Tree) -> Result<Self, SimError> {
        /// In radians of phase per second: one stride of both legs every 1.85 s.
        const STRIDE: f64 = 3.4;
        const THIGH: (f64, f64) = (-0.1, 0.28);
        const KNEE: (f64, f64) = (0.32, 0.18);
        const ARM_SWING: f64 = 0.35;
        const ARM_OUT: f64 = 0.12;
        const ELBOW: f64 = 0.3;
        // The ankle keeps the foot level: it undoes the thigh and the knee, whose sum is one
        // wave.
        let ankle_amplitude = THIGH.1.hypot(KNEE.1);
        let ankle_phase = -(KNEE.1).atan2(THIGH.1);
        let side = |name: &'static str, phase: f64, out: f64| {
            [
                ("thigh_pitch_joint", THIGH.0, -THIGH.1, phase),
                ("knee_joint", KNEE.0, KNEE.1, phase + PI / 2.),
                (
                    "ankle_pitch_joint",
                    -(THIGH.0 + KNEE.0),
                    ankle_amplitude,
                    phase + ankle_phase,
                ),
                ("arm_pitch_joint", 0., ARM_SWING, phase),
                ("arm_roll_joint", out, 0., 0.),
                ("elbow_pitch_joint", ELBOW, 0., 0.),
            ]
            .map(|(joint, centre, amplitude, phase)| (name, joint, centre, amplitude, phase))
        };
        let waves = side("left", 0., ARM_OUT)
            .into_iter()
            .chain(side("right", PI, -ARM_OUT))
            .map(|(side, joint, centre, amplitude, phase)| {
                let moving = tree.moving_joints();
                let joint = moving
                    .iter()
                    .position(|(candidate, _)| {
                        candidate
                            .name
                            .strip_prefix(side)
                            .and_then(|rest| rest.strip_prefix('_'))
                            == Some(joint)
                    })
                    .ok_or(SimError::NoJoint { robot, joint })?;
                Ok(Wave {
                    joint,
                    centre,
                    amplitude,
                    rate: STRIDE,
                    phase,
                })
            });
        Ok(Self {
            base: Base::Patrol {
                from_x: -2.5,
                to_x: 2.5,
                y: -0.8,
                speed: 0.45,
                turn_rate: 0.9,
            },
            waves: waves.collect::<Result<_, SimError>>()?,
            speed_up: 1.,
            wireless: true,
        })
    }

    /// The base pose, the heading along X and the joint positions `seconds` after the start.
    fn at(&self, seconds: f64, joint_count: usize) -> (Pose, f64, Vec<f32>) {
        let time = seconds * self.speed_up;
        let (pose, heading) = self.base.at(time);
        let joints = self
            .waves
            .iter()
            .fold(vec![0.; joint_count], |mut joints, wave| {
                let position = wave.centre + wave.amplitude * (wave.rate * time + wave.phase).sin();
                if let Some(joint) = joints.get_mut(wave.joint) {
                    *joint += position as f32;
                }
                joints
            });
        (pose, heading, joints)
    }
}

fn joint_index(robot: u32, tree: &Tree, joint: &'static str) -> Result<usize, SimError> {
    tree.moving_joints()
        .iter()
        .position(|(candidate, _)| candidate.name == joint)
        .ok_or(SimError::NoJoint { robot, joint })
}

/// Per-request deadline accounting, including pose construction and snapshot acquisition.
#[derive(Debug, Default)]
pub struct QueryTiming {
    pub requests: u64,
    pub worst: Duration,
    pub missed: u64,
    pub max_midpoints: usize,
    pub max_depth: u32,
    pub exhausted: u64,
    pub overlap_refusals: u64,
}

impl QueryTiming {
    fn record(&mut self, started: std::time::Instant, work: &fore::bounds::RetreatWork) {
        self.record_elapsed(started.elapsed(), work);
    }

    fn record_elapsed(&mut self, elapsed: Duration, work: &fore::bounds::RetreatWork) {
        self.requests += 1;
        self.worst = self.worst.max(elapsed);
        self.missed += u64::from(elapsed > fore::local::QUERY_TIMEOUT);
        self.max_midpoints = self.max_midpoints.max(work.queries);
        self.max_depth = self.max_depth.max(work.depth);
        self.exhausted += u64::from(work.exhausted);
        self.overlap_refusals += u64::from(work.overlapping);
    }

    pub fn meets_deadline(&self) -> bool {
        self.missed == 0 && self.max_midpoints <= fore::bounds::RETREAT_MAX_QUERIES
    }
}

#[cfg(test)]
mod query_deadline_tests {
    use super::*;

    #[test]
    fn proof_rejects_one_late_query_even_when_motion_completed() {
        let mut timing = QueryTiming::default();
        let work = fore::bounds::RetreatWork::default();
        timing.record_elapsed(fore::local::QUERY_TIMEOUT, &work);
        assert!(timing.meets_deadline());
        timing.record_elapsed(fore::local::QUERY_TIMEOUT + Duration::from_nanos(1), &work);
        assert_eq!(timing.missed, 1);
        assert!(!timing.meets_deadline());
    }
}

pub struct Simulation {
    scene: Scene,
    /// In the order they were given.
    robots: Vec<Simulated>,
    /// The next tick to produce.
    tick: u64,
    random: SplitMix64,
    qnx_jitter: bool,
    query_timing: QueryTiming,
}

struct Simulated {
    membership: Membership,
    /// The robot's place in the scene's robots.
    scene_index: usize,
    script: Script,
    motion: Option<crate::motion::Motion>,
    job: Option<Box<dyn Task>>,
    speed: f64,
    answer: fore::local::Answer,
    seq: u32,
    neighbours: Neighbours,
    workspace: fore::bounds::Workspace,
    models: fore::bounds::Models,
    in_flight: Vec<Arrival>,
    leaving: BTreeMap<u8, (u32, u8)>,
}

struct Arrival {
    at_ns: u64,
    robot: u32,
    packet: Packet,
}

enum Packet {
    State {
        cell: u8,
        seq: u32,
        sent_ns: u64,
        state: State,
    },
    Leave {
        cell: u8,
        seq: u32,
    },
    Pong(Exchange),
}

/// One robot at one tick.
struct Moment {
    pose: Pose,
    joints: Vec<f32>,
    cell: u8,
}

impl Simulation {
    /// A simulation of the scene's robots with these ids, each moving by its script.
    pub fn new(scene: Scene, scripts: Vec<(u32, Script)>, seed: u64) -> Result<Self, SimError> {
        let robots: Vec<Simulated> = scripts
            .into_iter()
            .map(|(id, script)| {
                let scene_index = scene.robot_index(id).ok_or(SimError::NoRobot(id))?;
                scene
                    .geometry(scene.robots[scene_index].model)
                    .ok_or(SimError::NoGeometry(id))?;
                Ok(Simulated {
                    membership: Membership::default(),
                    scene_index,
                    script,
                    motion: None,
                    job: None,
                    speed: 0.,
                    answer: fore::local::Answer::NoNeighbours,
                    seq: 0,
                    neighbours: Neighbours::new(id),
                    workspace: fore::bounds::Workspace::default(),
                    models: fore::bounds::Models::new(scene.models.clone()),
                    in_flight: Vec::new(),
                    leaving: BTreeMap::new(),
                })
            })
            .collect::<Result<_, SimError>>()?;
        for (index, a) in robots.iter().enumerate() {
            for b in &robots[index + 1..] {
                let (Base::Fixed(a_pose), Base::Fixed(b_pose)) = (&a.script.base, &b.script.base)
                else {
                    continue;
                };
                let a_robot = &scene.robots[a.scene_index];
                let b_robot = &scene.robots[b.scene_index];
                if a_robot.cell != b_robot.cell {
                    let reach = |robot: &fore::bridge::scene::Robot| {
                        let geometry = scene
                            .geometry(robot.model)
                            .ok_or(SimError::NoGeometry(robot.id))?;
                        Ok::<_, SimError>(geometry.reach())
                    };
                    let clearance =
                        cells::fixed_clearance(*a_pose, reach(a_robot)?, *b_pose, reach(b_robot)?);
                    if clearance <= 0. {
                        return Err(SimError::FixedOverlap {
                            a: a_robot.id,
                            b: b_robot.id,
                            clearance,
                        });
                    }
                }
            }
        }
        Ok(Self {
            scene,
            robots,
            tick: 0,
            random: SplitMix64(seed),
            qnx_jitter: false,
            query_timing: QueryTiming::default(),
        })
    }

    /// The demo of `docs/design.md`: every robot of [`crate::scene::demo`], with the robot `fault`
    /// names, if any, running [`FAULT_SPEED_UP`] times too fast.
    pub fn demo(scene: Scene, seed: u64, fault: Option<u32>) -> Result<Self, SimError> {
        const ARM_BASES: [(u32, f32, f32, f64, f32); 4] = [
            (1, -3.05, 0., 0., crate::motion::CELL_A_YIELD_GAP_M),
            (
                2,
                -1.35,
                std::f32::consts::PI,
                1.7,
                crate::motion::CELL_A_YIELD_GAP_M,
            ),
            (3, 1.35, 0., 3.1, crate::motion::CELL_B_YIELD_GAP_M),
            (
                4,
                3.05,
                std::f32::consts::PI,
                4.4,
                crate::motion::CELL_B_YIELD_GAP_M,
            ),
        ];
        Self::with_bases(scene, seed, fault, &ARM_BASES, true)
    }

    pub fn arms(scene: Scene, seed: u64, fault: Option<u32>) -> Result<Self, SimError> {
        Self::with_bases(
            scene,
            seed,
            fault,
            &[
                (1, -1.7, 0., 0., 0.),
                (2, -0.9, std::f32::consts::PI, 1.7, 0.),
            ],
            false,
        )
    }

    fn with_bases(
        scene: Scene,
        seed: u64,
        fault: Option<u32>,
        bases: &[(u32, f32, f32, f64, f32)],
        yielding: bool,
    ) -> Result<Self, SimError> {
        if let Some(fault) = fault {
            scene.robot_index(fault).ok_or(SimError::NoRobot(fault))?;
        }
        let scripts = scene
            .robots
            .iter()
            .map(|robot| {
                let id = robot.id;
                let tree = &scene
                    .geometry(robot.model)
                    .ok_or(SimError::NoGeometry(id))?
                    .tree();
                let script = match robot.model {
                    Model::RebotArm => {
                        let (_, x, yaw, phase, _) = bases
                            .iter()
                            .find(|base| base.0 == id)
                            .ok_or(SimError::NoRobot(id))?;
                        let pose = Pose {
                            x: *x,
                            y: 0.,
                            yaw: *yaw,
                        };
                        Script::arm(id, tree, pose, *phase)?
                    }
                    Model::Rpo => Script::humanoid(id, tree)?,
                    Model::GolfBall | Model::Golfer | Model::Target => {
                        return Err(SimError::NoGeometry(id));
                    }
                };
                Ok((
                    id,
                    Script {
                        speed_up: match fault == Some(id) {
                            true => FAULT_SPEED_UP,
                            false => 1.,
                        },
                        ..script
                    },
                ))
            })
            .collect::<Result<_, SimError>>()?;
        let mut simulation = Self::new(scene, scripts, seed)?;
        for simulated in &mut simulation.robots {
            let robot = &simulation.scene.robots[simulated.scene_index];
            let geometry = simulation
                .scene
                .geometry(robot.model)
                .ok_or(SimError::NoGeometry(robot.id))?;
            let base = match simulated.script.base {
                Base::Fixed(pose) => pose,
                _ => Pose {
                    x: 0.,
                    y: 0.,
                    yaw: 0.,
                },
            };
            let mut motion = crate::motion::Motion::new(
                robot.model,
                geometry.tree(),
                base,
                if robot.id == DEMO_HUMANOID_ID {
                    "figure8"
                } else {
                    "reach"
                },
                robot.id.saturating_sub(1),
                1.,
            )?;
            if let Some((_, _, _, _, gap)) = bases.iter().find(|row| row.0 == robot.id)
                && yielding
            {
                motion.enable_yield(geometry.tree(), *gap)?;
            } else if robot.model == Model::Rpo {
                motion.set_restart_gap(crate::motion::SLOW_DOWN_M)?;
            }
            simulated.workspace = fore::bounds::Workspace::for_shape(geometry)?;
            simulated.motion = Some(motion);
        }
        Ok(simulation)
    }

    pub fn attach(
        &mut self,
        id: u32,
        motion: crate::motion::Motion,
        task: Box<dyn Task>,
    ) -> Result<(), SimError> {
        let r = self
            .robots
            .iter_mut()
            .find(|r| self.scene.robots[r.scene_index].id == id)
            .ok_or(SimError::NoRobot(id))?;
        let shape = self
            .scene
            .geometry(self.scene.robots[r.scene_index].model)
            .ok_or(SimError::NoGeometry(id))?;
        r.workspace = fore::bounds::Workspace::for_shape(shape)?;
        r.motion = Some(motion);
        r.job = Some(task);
        Ok(())
    }

    pub fn controllers(&self) -> Vec<(u32, &crate::motion::Motion, f64)> {
        self.robots
            .iter()
            .filter_map(|simulated| {
                simulated.motion.as_ref().map(|motion| {
                    (
                        self.scene.robots[simulated.scene_index].id,
                        motion,
                        simulated.speed,
                    )
                })
            })
            .collect()
    }

    pub fn query_timing(&self) -> &QueryTiming {
        &self.query_timing
    }

    pub fn answers(&self) -> Vec<(u32, fore::local::Answer)> {
        self.robots
            .iter()
            .map(|simulated| {
                (
                    self.scene.robots[simulated.scene_index].id,
                    simulated.answer,
                )
            })
            .collect()
    }

    /// Stress the transport with QNX-like 0–20 ms delivery (10–30 ms sampled ages) and occasional late frames.
    pub fn enable_qnx_jitter(&mut self) {
        self.qnx_jitter = true;
    }

    /// Makes `robot` hold received states for `hold_ms`; false for unknown robots.
    pub fn set_delay(&mut self, robot: u32, hold_ms: u32) -> bool {
        let scene = &self.scene;
        let found = self
            .robots
            .iter_mut()
            .find(|simulated| scene.robots[simulated.scene_index].id == robot);
        found.is_some_and(|simulated| {
            simulated.neighbours.set_hold(hold_ms);
            true
        })
    }

    /// When the next events are due.
    pub fn next_tick_ns(&self) -> u64 {
        self.tick * TICK_NS
    }

    /// Produces every event up to `now_ns`, each with the time it arrives, in order.
    pub fn advance(
        &mut self,
        now_ns: u64,
        mut emit: impl FnMut(Event, u64),
    ) -> Result<(), SimError> {
        while self.tick * TICK_NS <= now_ns {
            self.step(&mut emit)?;
            self.tick += 1;
        }
        Ok(())
    }

    fn step(&mut self, emit: &mut impl FnMut(Event, u64)) -> Result<(), SimError> {
        let now_ns = self.tick * TICK_NS;
        let seconds = now_ns as f64 / NANOSECONDS_PER_SECOND as f64;
        let scene = &self.scene;
        let moments = self
            .robots
            .iter()
            .map(|simulated| {
                let robot = &scene.robots[simulated.scene_index];
                let joint_count = scene
                    .geometry(robot.model)
                    .map_or(0, |geometry| geometry.tree().joint_count());
                let (pose, joints) = if let Some(motion) = &simulated.motion {
                    (motion.pose(), motion.joints().to_vec())
                } else {
                    let (pose, _, joints) = simulated.script.at(seconds, joint_count);
                    (pose, joints)
                };
                let cell = match simulated.script.base {
                    Base::Fixed(_) => robot.cell,
                    Base::Patrol { .. } => cells::cell_at(&scene.cells, pose).unwrap_or(robot.cell),
                };
                Moment { pose, joints, cell }
            })
            .collect::<Vec<_>>();
        let state = |simulated: &Simulated, moment: &Moment| State {
            ballistic: None,
            box_event: simulated.job.as_ref().and_then(|task| task.event()),
            model: scene.robots[simulated.scene_index].model,
            cell: moment.cell,
            pose: moment.pose,
            horizon_ms: crate::motion::HORIZON_MS,
            joints: moment.joints.clone(),
            plan: simulated
                .motion
                .as_ref()
                .map_or_else(|| moment.joints.clone(), |motion| motion.plan()),
            model_id: scene
                .geometry(scene.robots[simulated.scene_index].model)
                .map_or([0; 32], |g| g.id()),
        };

        self.robots
            .iter()
            .zip(&moments)
            .for_each(|(simulated, moment)| {
                let truth = Event::Truth {
                    robot: scene.robots[simulated.scene_index].id,
                    sent_ns: now_ns,
                    state: state(simulated, moment),
                };
                emit(truth, now_ns);
            });

        if self.tick.is_multiple_of(TICKS_PER_STATE) {
            for (simulated, moment) in self.robots.iter_mut().zip(&moments) {
                let robot = &scene.robots[simulated.scene_index];
                let previous = simulated.membership.cells.clone();
                match simulated.script.base {
                    Base::Fixed(_) => {
                        simulated.membership.cells = [robot.cell].into();
                    }
                    Base::Patrol { speed, .. } => {
                        let geometry = scene
                            .geometry(robot.model)
                            .ok_or(SimError::NoGeometry(robot.id))?;
                        simulated.membership.update(
                            &scene.cells,
                            moment.pose,
                            geometry.reach(),
                            if simulated.motion.is_some() {
                                fore::model::Limits::of(robot.model).base_speed
                            } else {
                                speed
                            },
                            Duration::ZERO,
                        );
                    }
                }
                for cell in previous.difference(&simulated.membership.cells) {
                    simulated.neighbours.leave_cell(*cell);
                    simulated
                        .leaving
                        .insert(*cell, (simulated.seq, LEAVE_REPEATS));
                }
                simulated
                    .leaving
                    .retain(|cell, _| !simulated.membership.cells.contains(cell));
            }
            for sender in 0..self.robots.len() {
                let id = scene.robots[self.robots[sender].scene_index].id;
                let wireless = self.robots[sender].script.wireless;
                let leaves = self.robots[sender].leaving.clone();
                for (cell, (seq, _)) in leaves {
                    emit(
                        Event::Leave {
                            robot: id,
                            cell,
                            seq,
                        },
                        now_ns,
                    );
                    for (receiver, simulated) in self.robots.iter_mut().enumerate() {
                        if receiver != sender && simulated.membership.cells.contains(&cell) {
                            simulated.in_flight.push(Arrival {
                                at_ns: now_ns
                                    + self.random.network_delay(
                                        wireless || simulated.script.wireless,
                                        self.qnx_jitter,
                                    ),
                                robot: id,
                                packet: Packet::Leave { cell, seq },
                            });
                        }
                    }
                }
                self.robots[sender].leaving.retain(|_, (_, remaining)| {
                    *remaining -= 1;
                    *remaining > 0
                });
            }
            for (sender, moment) in moments.iter().enumerate() {
                let robot = &scene.robots[self.robots[sender].scene_index];
                let id = robot.id;
                let seq = self.robots[sender].seq;
                self.robots[sender].seq = seq.wrapping_add(1);
                for cell in &self.robots[sender].membership.cells {
                    emit(
                        Event::Published {
                            robot: id,
                            seq,
                            sent_ns: now_ns,
                            state: State {
                                cell: *cell,
                                ..state(&self.robots[sender], moment)
                            },
                        },
                        now_ns,
                    );
                }
                let sender_cells = self.robots[sender].membership.cells.clone();

                let wireless = self.robots[sender].script.wireless;
                let sampled = state(&self.robots[sender], moment);
                for (receiver, simulated) in self.robots.iter_mut().enumerate() {
                    if receiver == sender {
                        continue;
                    }
                    for cell in simulated.membership.cells.intersection(&sender_cells) {
                        simulated.in_flight.push(Arrival {
                            at_ns: now_ns
                                + self.random.network_delay(
                                    wireless || simulated.script.wireless,
                                    self.qnx_jitter,
                                ),
                            robot: id,
                            packet: Packet::State {
                                cell: *cell,
                                seq,
                                sent_ns: now_ns,
                                state: State {
                                    cell: *cell,
                                    ..sampled.clone()
                                },
                            },
                        });
                    }
                }
            }
        }

        let links = self
            .robots
            .iter()
            .map(|simulated| {
                (
                    scene.robots[simulated.scene_index].id,
                    simulated.script.wireless,
                )
            })
            .collect::<Vec<_>>();
        for simulated in &mut self.robots {
            simulated.receive(now_ns, &links, &mut self.random);
            if self.tick.is_multiple_of(TICKS_PER_PING) {
                for &(id, wireless) in &links {
                    if simulated.neighbours.contains(id) {
                        simulated.ping(id, now_ns, wireless, &mut self.random);
                    }
                }
            }
            if let Some(motion) = &mut simulated.motion {
                let robot = &scene.robots[simulated.scene_index];
                let shape = scene
                    .geometry(robot.model)
                    .ok_or(SimError::NoGeometry(robot.id))?;
                if let Some(job) = &mut simulated.job {
                    let started = std::time::Instant::now();
                    let watch = motion.plan();
                    let own = simulated
                        .workspace
                        .planned(shape, motion.pose(), &watch)
                        .ok()
                        .flatten();
                    let watched = simulated
                        .neighbours
                        .snapshot(now_ns)
                        .watched_clearance(robot.id, own, 11);
                    self.query_timing
                        .record(started, &fore::bounds::RetreatWork::default());
                    job.watch(now_ns, watched);
                    job.update(motion, TICK_NS, simulated.speed)?;
                }
                let started = std::time::Instant::now();
                let plan = motion.plan();
                let (current, own) = simulated
                    .workspace
                    .motion_poses(shape, motion.pose(), motion.joints(), &plan)
                    .unwrap_or((None, None));
                let snapshot = simulated.neighbours.snapshot(now_ns);
                let mut work = fore::bounds::RetreatWork::default();
                let answer = snapshot.motion_clearance_with_work(robot.id, current, own, &mut work);
                self.query_timing.record(started, &work);
                simulated.answer = answer;
                let started = std::time::Instant::now();
                let watch_plan = motion.watch_plan();
                let watched_own = simulated
                    .workspace
                    .planned(shape, motion.pose(), &watch_plan)
                    .ok()
                    .flatten();
                let watched = snapshot.watched_clearance(
                    robot.id,
                    watched_own,
                    u64::from(DEMO_HUMANOID_ID) + 1,
                );
                self.query_timing
                    .record(started, &fore::bounds::RetreatWork::default());
                simulated.speed = if self.tick < DEMO_STARTUP_TICKS {
                    0.
                } else {
                    motion.speed_scale(answer)
                };
                if motion.observe(now_ns, watched) {
                    simulated.speed = 0.;
                }
                for _ in 0..simulated.script.speed_up as usize {
                    motion.step(TICK_NS, simulated.speed);
                    if let Some(job) = &mut simulated.job {
                        job.sync_holder(motion)?;
                    }
                }
            }
            if self.tick.is_multiple_of(TICKS_PER_VIEW) {
                emit(
                    Event::View {
                        viewer: scene.robots[simulated.scene_index].id,
                        entries: simulated.neighbours.snapshot(now_ns).view(),
                    },
                    now_ns,
                );
            }
        }
        Ok(())
    }
}

impl Simulated {
    fn ping(&mut self, robot: u32, sent_ns: u64, wireless: bool, random: &mut SplitMix64) {
        let link = delay(wireless || self.script.wireless);
        let received_ns = sent_ns + random.within(&link);
        let replied_ns = received_ns + random.within(&link);
        self.neighbours.ping(robot, sent_ns);
        self.in_flight.push(Arrival {
            at_ns: replied_ns,
            robot,
            packet: Packet::Pong(Exchange {
                ping_sent_ns: sent_ns,
                ping_received_ns: received_ns,
                pong_sent_ns: received_ns,
                pong_received_ns: replied_ns,
            }),
        });
    }

    fn receive(&mut self, now_ns: u64, links: &[(u32, bool)], random: &mut SplitMix64) {
        while let Some(index) = self
            .in_flight
            .iter()
            .enumerate()
            .filter(|(_, arrival)| arrival.at_ns <= now_ns)
            .min_by_key(|(_, arrival)| arrival.at_ns)
            .map(|(index, _)| index)
        {
            let Arrival {
                at_ns,
                robot,
                packet,
            } = self.in_flight.remove(index);
            match packet {
                Packet::State {
                    cell,
                    seq,
                    sent_ns,
                    state,
                } => {
                    if !self.membership.cells.contains(&cell) {
                        continue;
                    }
                    if let Some(job) = &mut self.job {
                        job.receive(robot, state.box_event);
                    }
                    let known = self.neighbours.contains(robot);
                    let Ok(heard) = fore::twin::ingest(
                        &mut self.neighbours,
                        &mut self.workspace,
                        &self.models,
                        &fore::wire::Message {
                            robot,
                            seq,
                            sent_ns,
                            body: fore::wire::Body::State(state),
                        },
                        at_ns,
                    ) else {
                        continue;
                    };
                    if !known || heard == fore::twin::Heard::Restarted {
                        let wireless = links.iter().any(|(id, wireless)| *id == robot && *wireless);
                        self.ping(robot, at_ns, wireless, random);
                    }
                }
                Packet::Leave { cell, seq } => {
                    let _ = fore::twin::ingest(
                        &mut self.neighbours,
                        &mut self.workspace,
                        &self.models,
                        &fore::wire::Message {
                            robot,
                            seq,
                            sent_ns: at_ns,
                            body: fore::wire::Body::Leave { cell },
                        },
                        at_ns,
                    );
                }
                Packet::Pong(exchange) => {
                    self.neighbours.pong(robot, exchange);
                }
            }
        }
    }
}

fn delay(wireless: bool) -> RangeInclusive<u64> {
    match wireless {
        true => WIRELESS_DELAY_NS,
        false => WIRED_DELAY_NS,
    }
}

/// The SplitMix64 generator: small, and the same on every machine.
struct SplitMix64(u64);

impl SplitMix64 {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mixed = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        let mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        mixed ^ (mixed >> 31)
    }

    fn network_delay(&mut self, wireless: bool, stress: bool) -> u64 {
        if stress {
            let late = self.next().is_multiple_of(STRESS_LATE_EVERY);
            self.within(&STRESS_DELAY_NS) + if late { STRESS_LATE_NS } else { 0 }
        } else {
            self.within(&delay(wireless))
        }
    }

    fn within(&mut self, range: &RangeInclusive<u64>) -> u64 {
        range.start() + self.next() % (range.end() - range.start() + 1)
    }
}

#[cfg(test)]
mod tests {
    use fore::bridge::world::World;

    use super::fixtures::two_spinners;
    use super::*;

    const SECOND: u64 = 1_000_000_000;

    /// The spinner's arm swinging at up to 1.8 rad/s, under its 2 rad/s.
    fn swing(x: f32, phase: f64, speed_up: f64) -> Script {
        Script {
            base: Base::Fixed(Pose { x, y: 0., yaw: 0. }),
            waves: vec![Wave {
                joint: 0,
                centre: 0.,
                amplitude: 1.5,
                rate: 1.2,
                phase,
            }],
            speed_up,
            wireless: false,
        }
    }

    fn simulation(seed: u64, speed_up_of_2: f64) -> Simulation {
        let scripts = vec![(1, swing(0., 0., 1.)), (2, swing(3., 2., speed_up_of_2))];
        Simulation::new(two_spinners(), scripts, seed).expect("both robots are in the scene")
    }

    fn events(simulation: &mut Simulation, until_ns: u64) -> Vec<(Event, u64)> {
        let mut events = Vec::new();
        simulation
            .advance(until_ns, |event, at_ns| events.push((event, at_ns)))
            .expect("the swing stays within the spinner's limits");
        events
    }

    fn run(mut simulation: Simulation, until_ns: u64) -> fore::bridge::frame::Frame {
        let mut world = World::new(two_spinners(), 0, false);
        simulation
            .advance(until_ns, |event, at_ns| world.apply(event, at_ns))
            .expect("the swing stays within the spinner's limits");
        world.frame(until_ns)
    }

    #[test]
    fn five_slow_robots_record_at_20_hz_without_alternating_radii() {
        use fore::bridge::recording::Recorder;
        use fore::bridge::recording::Recording;
        use fore::bridge::recording::rounded;
        const FRAME_NS: u64 = 50_000_000;
        // Display stability budget: five millimetres between 50 ms frames on wired links.
        const RADIUS_CHANGE_M: f64 = 0.005;
        let mut scene = two_spinners();
        scene.robots = (1..=5)
            .map(|id| {
                let mut robot = scene.robots[0].clone();
                robot.id = id;
                robot.name = format!("spinner-{id}");
                robot
            })
            .collect();
        let scripts = (1..=5)
            .map(|id| (id, swing(0., f64::from(id), 0.01)))
            .collect();
        let mut simulation =
            Simulation::new(scene.clone(), scripts, 1).expect("five slow spinners share the cell");
        let mut world = World::new(scene, 0, true);
        let hello = serde_json::to_string(&world.hello(true, None).expect("valid hello fixture"))
            .expect("serialize hello");
        let mut recorder = Recorder::new(Vec::new(), &hello, 20).expect("20 Hz recorder");
        for tick in 0..=200 {
            let now = tick * FRAME_NS + 5_000_000;
            simulation
                .advance(now, |event, at| world.apply(event, at))
                .expect("valid motion");
            let mut frame = world.frame(now);
            world.recording_envelope(now, &mut frame);
            let frame = serde_json::to_value(frame).expect("serialize frame");
            recorder
                .frame(now, &rounded(frame).to_string())
                .expect("record frame");
        }
        let bytes = recorder.finish().expect("finish gzip");
        let recording = Recording::read(bytes.as_slice()).expect("read new recording");
        assert_eq!(recording.frames.len(), 201);
        let frames = recording
            .frames
            .iter()
            .map(|(_, text)| {
                serde_json::from_str::<serde_json::Value>(text).expect("recorded JSON")
            })
            .collect::<Vec<_>>();
        let mut compared = 0;
        for pair in frames[20..].windows(2) {
            for view in pair[0]["views"].as_array().expect("views") {
                let next = pair[1]["views"]
                    .as_array()
                    .expect("views")
                    .iter()
                    .find(|next| next["viewer"] == view["viewer"])
                    .expect("same viewer");
                for neighbor in view["neighbors"].as_array().expect("neighbors") {
                    let next = next["neighbors"]
                        .as_array()
                        .expect("neighbors")
                        .iter()
                        .find(|next| next["id"] == neighbor["id"])
                        .expect("same neighbor");
                    for (a, b) in neighbor["capsules"]
                        .as_array()
                        .expect("capsules")
                        .iter()
                        .zip(next["capsules"].as_array().expect("capsules"))
                    {
                        let change = (a["radius"].as_f64().expect("radius")
                            - b["radius"].as_f64().expect("radius"))
                        .abs();
                        assert!(
                            change <= RADIUS_CHANGE_M,
                            "radius change {change} at {}",
                            pair[1]["t"]
                        );
                        compared += 1;
                    }
                }
            }
        }
        assert_eq!(compared, 7200);
    }

    #[test]
    fn same_seed_gives_the_same_events() {
        let first = events(&mut simulation(5, 1.), 3 * SECOND);
        assert_eq!(first, events(&mut simulation(5, 1.), 3 * SECOND));
        assert_ne!(first, events(&mut simulation(6, 1.), 3 * SECOND));
    }

    #[test]
    fn each_tick_has_truth_and_every_second_a_twin_and_a_view() {
        let events = events(&mut simulation(1, 1.), SECOND - 1);
        let count =
            |wanted: fn(&Event) -> bool| events.iter().filter(|(event, _)| wanted(event)).count();
        assert_eq!(count(|event| matches!(event, Event::Truth { .. })), 200);
        assert_eq!(count(|event| matches!(event, Event::Published { .. })), 100);
        assert_eq!(count(|event| matches!(event, Event::View { .. })), 100);
    }

    #[test]
    fn robots_within_their_caps_never_leave_their_cones() {
        let frame = run(simulation(1, 1.), 60 * SECOND);
        // The first view that holds a state is at tick 2, so the truths of ticks 3 to 6000 are
        // checked: two robots of two links each.
        assert_eq!(frame.metrics.checked, 5998 * 2 * 2);
        assert_eq!(frame.metrics.violations, 0);
        assert_eq!(frame.metrics.unchecked, 0);
        assert_eq!(frame.metrics.invalid, 0);
        assert_eq!(frame.violations, []);
    }

    #[test]
    fn robot_breaking_its_cap_leaves_its_cone_and_is_named() {
        let frame = run(simulation(1, FAULT_SPEED_UP), 60 * SECOND);
        assert_eq!(frame.metrics.checked, 5998 * 2 * 2);
        assert_eq!(frame.metrics.violations, 5464);
        let named = frame
            .violations
            .iter()
            .map(|violation| (violation.viewer, violation.robot, violation.link.as_str()))
            .collect::<Vec<_>>();
        assert_eq!(named, [(1, 2, "arm")]);
    }

    #[test]
    fn injected_delay_makes_every_held_state_that_much_older() {
        let held = |hold_ms| {
            let mut simulation = simulation(1, 1.);
            simulation.set_delay(1, hold_ms);
            events(&mut simulation, SECOND);
            let snapshot = simulation.robots[0].neighbours.snapshot(SECOND);
            let seen = &snapshot.seen[0];
            (seen.state, snapshot.hold_ns)
        };
        // At 1 s the latest arrival is sequence 49, sampled at 980 ms.
        // A 100 ms hold instead releases sequence 44, sampled at 880 ms.
        assert_eq!(held(0), (Some(49), 0));
        assert_eq!(held(100), (Some(44), 100_000_000));
    }

    #[test]
    fn delay_for_a_robot_that_is_not_simulated_is_refused() {
        assert!(!simulation(1, 1.).set_delay(3, 50));
    }

    #[test]
    fn patrol_walks_out_then_turns_about() {
        let patrol = Base::Patrol {
            from_x: -2.,
            to_x: 2.,
            y: -1.,
            speed: 0.5,
            turn_rate: 1.,
        };
        let pose = |x, yaw| Pose { x, y: -1., yaw };
        assert_eq!(patrol.at(0.), (pose(-2., 0.), 1.));
        assert_eq!(patrol.at(4.), (pose(0., 0.), 1.));
        assert_eq!(patrol.at(8.5), (pose(2., 0.5), -1.));
    }

    #[test]
    fn overlapping_fixed_reaches_in_different_cells_are_rejected() {
        let mut scene = two_spinners();
        scene.robots[1].cell = 1;
        let scripts = vec![(1, swing(0., 0., 1.)), (2, swing(1., 0., 1.))];
        assert!(matches!(
            Simulation::new(scene, scripts, 1),
            Err(SimError::FixedOverlap { a: 1, b: 2, .. })
        ));
    }

    #[test]
    fn demo_fixed_reaches_have_positive_cross_cell_clearance() {
        let scene = crate::scene::demo(
            cells::ARM_URDF,
            include_str!("../../../src/cells/humanoid.urdf"),
        )
        .expect("demo geometry");
        let sim = Simulation::demo(scene, 1, None).expect("separated fixed reaches");
        let mut pairs = 0;
        let mut minimum = f64::INFINITY;
        for (index, a) in sim.robots.iter().enumerate() {
            for b in &sim.robots[index + 1..] {
                let (Base::Fixed(a_pose), Base::Fixed(b_pose)) = (&a.script.base, &b.script.base)
                else {
                    continue;
                };
                let a_robot = &sim.scene.robots[a.scene_index];
                let b_robot = &sim.scene.robots[b.scene_index];
                assert_eq!(
                    cells::cell_at(&sim.scene.cells, *a_pose),
                    Some(a_robot.cell)
                );
                if a_robot.cell == b_robot.cell {
                    continue;
                }
                let reach = |model| {
                    let geometry = sim.scene.geometry(model).expect("geometry");
                    geometry.reach()
                };
                let clearance = cells::fixed_clearance(
                    *a_pose,
                    reach(a_robot.model),
                    *b_pose,
                    reach(b_robot.model),
                );
                assert!(
                    clearance > 0.,
                    "arms {} and {}: {clearance} m",
                    a_robot.id,
                    b_robot.id
                );
                minimum = minimum.min(clearance);
                pairs += 1;
            }
        }
        assert_eq!(pairs, 4);
        println!("minimum cross-cell fixed-arm reach clearance: {minimum:.6} m");
    }

    #[test]
    fn demo_regions_retain_membership_around_the_crossing() {
        let scene = crate::scene::demo(
            fore::cells::ARM_URDF,
            include_str!("../../../src/cells/humanoid.urdf"),
        )
        .expect("demo geometry matches");
        let mut world = World::new(scene.clone(), 0, false);
        let mut simulation = Simulation::demo(scene, 1, None).expect("demo scripts match");
        let mut leaves = [0; 2];
        simulation
            .advance(60 * SECOND, |event, at| {
                if let Event::Leave {
                    robot: 10, cell, ..
                } = &event
                {
                    leaves[*cell as usize] += 1;
                }
                world.apply(event, at);
            })
            .expect("demo stays within limits");
        assert_eq!(leaves, [0, 0]);
        let frame = world.frame(60 * SECOND);
        assert_eq!(
            (
                frame.metrics.violations,
                frame.metrics.invalid,
                frame.metrics.unchecked
            ),
            (0, 0, 0)
        );
        assert_eq!(frame.metrics.leaves, 0);
    }

    #[test]
    fn arrived_states_are_untrusted_during_the_first_hold() {
        let mut simulation = simulation(1, 1.);
        simulation.set_delay(1, 200);
        let events = events(&mut simulation, 40_000_000);
        let entries = events
            .iter()
            .find_map(|(event, at)| match event {
                Event::View { viewer: 1, entries } if *at == 40_000_000 => Some(entries),
                _ => None,
            })
            .expect("view at 40 ms");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].robot, 2);
        assert_eq!(entries[0].age_ns, fore::wire::AGE_UNBOUNDED);
    }

    #[test]
    fn unknown_model_recovers_only_after_known_state_and_clock() {
        let mut simulation = simulation(1, 1.);
        let receiver = &mut simulation.robots[0];
        receiver.membership.cells = [0].into();
        let known_id = simulation.scene.models[0].id();
        for (seq, model_id) in [(1, [0; 32]), (2, known_id)] {
            receiver.in_flight = vec![Arrival {
                at_ns: 0,
                robot: 2,
                packet: Packet::State {
                    cell: 0,
                    seq,
                    sent_ns: 0,
                    state: State {
                        ballistic: None,
                        box_event: None,
                        model: Model::RebotArm,
                        model_id,
                        cell: 0,
                        pose: Pose {
                            x: 3.,
                            y: 0.,
                            yaw: 0.,
                        },
                        horizon_ms: 0,
                        joints: vec![0.],
                        plan: vec![0.],
                    },
                },
            }];
            receiver.receive(0, &[], &mut simulation.random);
            let snapshot = receiver.neighbours.snapshot(0);
            assert_eq!(snapshot.seen.len(), 1);
            assert_eq!(snapshot.seen[0].state.is_some(), seq == 2);
            assert_eq!(snapshot.seen[0].age_ns, None);
        }
        receiver.neighbours.ping(2, 0);
        receiver.in_flight = vec![Arrival {
            at_ns: 0,
            robot: 2,
            packet: Packet::Pong(Exchange {
                ping_sent_ns: 0,
                ping_received_ns: 0,
                pong_sent_ns: 0,
                pong_received_ns: 0,
            }),
        }];
        receiver.receive(0, &[], &mut simulation.random);
        assert_eq!(receiver.neighbours.snapshot(0).seen[0].age_ns, Some(0));
    }

    #[test]
    fn lost_leave_retains_a_neighbour_and_reordered_leave_preserves_rejoin() {
        let mut simulation = simulation(1, 1.);
        let receiver = &mut simulation.robots[0];
        receiver.membership.cells = [0, 1].into();
        let state = |at_ns, seq, cell| Arrival {
            at_ns,
            robot: 2,
            packet: Packet::State {
                cell,
                seq,
                sent_ns: at_ns,
                state: State {
                    ballistic: None,
                    box_event: None,
                    model: Model::RebotArm,
                    model_id: two_spinners().models[0].id(),
                    cell,
                    pose: Pose {
                        x: 3.,
                        y: 0.,
                        yaw: 0.,
                    },
                    horizon_ms: 0,
                    joints: vec![0.],
                    plan: vec![0.],
                },
            },
        };
        receiver.in_flight = vec![state(1, 10, 0), state(2, 10, 1)];
        receiver.receive(10, &[], &mut simulation.random);
        // Dropping every LEAVE cannot expire either heard cell.
        receiver.receive(60 * SECOND, &[], &mut simulation.random);
        assert!(receiver.neighbours.contains(2));
        receiver.in_flight = vec![Arrival {
            at_ns: 60 * SECOND + 1,
            robot: 2,
            packet: Packet::Leave { cell: 0, seq: 11 },
        }];
        receiver.receive(60 * SECOND + 1, &[], &mut simulation.random);
        assert!(receiver.neighbours.contains(2));
        receiver.in_flight = vec![
            Arrival {
                at_ns: 60 * SECOND + 3,
                robot: 2,
                packet: Packet::Leave { cell: 0, seq: 11 },
            },
            state(60 * SECOND + 2, 12, 0),
            Arrival {
                at_ns: 60 * SECOND + 4,
                robot: 2,
                packet: Packet::Leave { cell: 1, seq: 11 },
            },
        ];
        receiver.receive(60 * SECOND + 4, &[], &mut simulation.random);
        assert!(receiver.neighbours.contains(2));
        assert_eq!(
            receiver.neighbours.snapshot(60 * SECOND + 4).seen[0].state,
            Some(12)
        );
        receiver.in_flight = vec![Arrival {
            at_ns: 60 * SECOND + 5,
            robot: 2,
            packet: Packet::Leave { cell: 0, seq: 13 },
        }];
        receiver.receive(60 * SECOND + 5, &[], &mut simulation.random);
        assert!(!receiver.neighbours.contains(2));
    }

    #[test]
    #[ignore = "needs the robot models: scripts/fetch-models"]
    fn demo_robots_stay_in_their_cones_unless_one_is_faulty() {
        let scene = crate::scene::with_models(vec![
            fore::bounds::Shape::load_urdf(
                Model::RebotArm,
                std::path::Path::new(fore::bounds::ARM_URDF_PATH),
            )
            .expect("loaded model"),
            fore::bounds::Shape::load_urdf(
                Model::Rpo,
                std::path::Path::new(fore::bounds::HUMANOID_URDF_PATH),
            )
            .expect("loaded model"),
        ])
        .expect("demo scene");
        let run = |fault| {
            let mut world = World::new(scene.clone(), 0, false);
            Simulation::demo(scene.clone(), 1, fault)
                .expect("the demo's motion names joints the models have")
                .advance(120 * SECOND, |event, at_ns| world.apply(event, at_ns))
                .expect("the demo's motion stays within the models' limits");
            world.frame(120 * SECOND).metrics
        };
        let sound = run(None);
        assert_eq!(
            (sound.violations, sound.unchecked, sound.invalid),
            (0, 0, 0)
        );
        assert!(sound.checked > 0);
        assert_eq!(sound.belief_violations, 0);
        assert!(sound.belief_passed > 0);
        // The exact count depends on this controller's stops and route, not the claim contract.
        for fault in [1, 10] {
            let metrics = run(Some(fault));
            assert!(metrics.violations > 0, "fault {fault} must break its claim");
            assert!(
                metrics.belief_violations > 0,
                "fault {fault} must escape held cones"
            );
        }
    }
}

pub trait Task {
    fn event(&self) -> Option<fore::wire::BoxEvent>;
    fn receive(&mut self, sender: u32, event: Option<fore::wire::BoxEvent>);
    fn watch(&mut self, now: u64, answer: fore::local::Answer);
    fn update(
        &mut self,
        motion: &mut crate::motion::Motion,
        dt: u64,
        speed: f64,
    ) -> anyhow::Result<()>;
    fn sync_holder(&mut self, motion: &crate::motion::Motion) -> anyhow::Result<()>;
}

impl fore::bridge::Simulation for Simulation {
    fn advance(
        &mut self,
        now: u64,
        emit: &mut dyn FnMut(fore::bridge::Event, u64),
    ) -> anyhow::Result<()> {
        Ok(self.advance(now, emit)?)
    }
    fn next_tick_ns(&self) -> u64 {
        self.next_tick_ns()
    }
    fn set_delay(&mut self, robot: u32, hold_ms: u32) -> bool {
        self.set_delay(robot, hold_ms)
    }
}

#[cfg(test)]
#[path = "../../../tests/support/scene.rs"]
mod fixtures;
