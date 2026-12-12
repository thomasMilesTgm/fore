//! Robots simulated inside the bridge, for a viewer with no QNX nodes behind it.
//!
//! It produces the events the network would: each robot's ground truth, the twin it publishes
//! (from the same [`Cones`](crate::cone::Cones) a twin daemon uses), and each robot's view of its
//! neighbors, after a made-up network delay and the injected delay. Time is the caller's: the
//! same seed and the same calls give the same events.

use std::collections::VecDeque;
use std::f64::consts::PI;
use std::f64::consts::TAU;
use std::ops::RangeInclusive;
use std::time::Duration;

use crate::bridge::Event;
use crate::bridge::scene::Scene;
use crate::cone::ConeError;
use crate::kinematics::KinematicsError;
use crate::kinematics::Tree;
use crate::kinematics::base_frame;
use crate::wire::DELAY_UNKNOWN;
use crate::wire::Model;
use crate::wire::Pose;
use crate::wire::State;
use crate::wire::ViewEntry;

/// Ground truth is produced this often: 100 times a second.
pub const TICK_NS: u64 = 10_000_000;
/// A twin is published every second tick: 50 times a second.
const TICKS_PER_STATE: u64 = 2;
/// A view is produced every fifth tick: 20 times a second.
const TICKS_PER_VIEW: u64 = 5;
/// Each pair of robots measures its delay once a second.
const TICKS_PER_PING: u64 = 100;
/// A robot forgets a neighbor's state when nothing newer has arrived for this long.
const FORGOTTEN_AFTER_NS: u64 = 200_000_000;
/// One way, between two robots on the cell's wired network.
const WIRED_DELAY_NS: RangeInclusive<u64> = 200_000..=600_000;
/// One way, where either robot is on the slower wireless link.
const WIRELESS_DELAY_NS: RangeInclusive<u64> = 4_000_000..=12_000_000;
/// A walking robot also listens to the cell this far ahead of it, in metres.
const LOOK_AHEAD: f64 = 1.;
/// How many times too fast a faulty robot's controller runs its motion.
pub const FAULT_SPEED_UP: f64 = 8.;

use crate::time::NANOSECONDS_PER_SECOND;
const NS_PER_MS: u64 = 1_000_000;

#[derive(Debug, thiserror::Error)]
pub enum SimError {
    #[error("robot {0} is not in the scene")]
    NoRobot(u32),
    #[error("the scene has no geometry for robot {0}'s model")]
    NoGeometry(u32),
    #[error("the motion for robot {robot} names joint `{joint}`, which its model does not have")]
    NoJoint { robot: u32, joint: &'static str },
    #[error("robot {robot}'s motion leaves what its model allows")]
    Motion { robot: u32, source: KinematicsError },
    #[error("robot {robot}'s capsules cannot be published")]
    Capsules { robot: u32, source: ConeError },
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

pub struct Simulation {
    scene: Scene,
    /// In the order they were given.
    robots: Vec<Simulated>,
    /// The next tick to produce.
    tick: u64,
    random: SplitMix64,
}

struct Simulated {
    /// The robot's place in the scene's robots.
    scene_index: usize,
    script: Script,
    seq: u32,
    hold_ns: u64,
    /// What this robot holds of each simulated robot, in their order. Its own is unused.
    neighbors: Vec<Neighbor>,
}

#[derive(Default)]
struct Neighbor {
    /// States on their way, oldest first.
    in_flight: VecDeque<Sent>,
    held: Option<Sent>,
    /// The latest ping's round trip.
    round_trip_ns: u64,
}

#[derive(Clone, Copy)]
struct Sent {
    seq: u32,
    sent_ns: u64,
    arrives_ns: u64,
}

/// One robot at one tick.
struct Moment {
    pose: Pose,
    /// 1 or −1 along X.
    heading: f64,
    joints: Vec<f32>,
    cell: u8,
}

impl Simulation {
    /// A simulation of the scene's robots with these ids, each moving by its script.
    pub fn new(scene: Scene, scripts: Vec<(u32, Script)>, seed: u64) -> Result<Self, SimError> {
        let count = scripts.len();
        let robots = scripts
            .into_iter()
            .map(|(id, script)| {
                let scene_index = scene.robot_index(id).ok_or(SimError::NoRobot(id))?;
                scene
                    .geometry(scene.robots[scene_index].model)
                    .ok_or(SimError::NoGeometry(id))?;
                Ok(Simulated {
                    scene_index,
                    script,
                    seq: 0,
                    hold_ns: 0,
                    neighbors: (0..count).map(|_| Neighbor::default()).collect(),
                })
            })
            .collect::<Result<_, SimError>>()?;
        Ok(Self {
            scene,
            robots,
            tick: 0,
            random: SplitMix64(seed),
        })
    }

    /// The demo of `docs/design.md`: every robot of [`Scene::demo`], with the robot `fault`
    /// names, if any, running [`FAULT_SPEED_UP`] times too fast.
    pub fn demo(scene: Scene, seed: u64, fault: Option<u32>) -> Result<Self, SimError> {
        const ARM_BASES: [(u32, f32, f32, f64); 4] = [
            (1, -1.7, 0., 0.),
            (2, -0.9, std::f32::consts::PI, 1.7),
            (3, 0.9, 0., 3.1),
            (4, 1.7, std::f32::consts::PI, 4.4),
        ];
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
                    .tree;
                let script = match robot.model {
                    Model::RebotArm => {
                        let (_, x, yaw, phase) = ARM_BASES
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
        Self::new(scene, scripts, seed)
    }

    /// Makes `robot` hold every state it receives for `hold_ms` before using it. False where no
    /// such robot is simulated.
    pub fn set_delay(&mut self, robot: u32, hold_ms: u32) -> bool {
        let scene = &self.scene;
        let found = self
            .robots
            .iter_mut()
            .find(|simulated| scene.robots[simulated.scene_index].id == robot);
        found.is_some_and(|simulated| {
            simulated.hold_ns = u64::from(hold_ms) * NS_PER_MS;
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
                    .map_or(0, |geometry| geometry.tree.joint_count());
                let (pose, heading, joints) = simulated.script.at(seconds, joint_count);
                let cell = match simulated.script.base {
                    Base::Fixed(_) => robot.cell,
                    Base::Patrol { .. } => cell_at(scene, f64::from(pose.x)).unwrap_or(robot.cell),
                };
                Moment {
                    pose,
                    heading,
                    joints,
                    cell,
                }
            })
            .collect::<Vec<_>>();
        let state = |simulated: &Simulated, moment: &Moment| State {
            model: scene.robots[simulated.scene_index].model,
            cell: moment.cell,
            pose: moment.pose,
            horizon_ms: 0,
            joints: moment.joints.clone(),
            plan: moment.joints.clone(),
            capsules: Vec::new(),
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
            for (sender, moment) in moments.iter().enumerate() {
                let robot = &scene.robots[self.robots[sender].scene_index];
                let id = robot.id;
                let geometry = scene
                    .geometry(robot.model)
                    .ok_or(SimError::NoGeometry(id))?;
                let base = base_frame(moment.pose, f64::from(geometry.base_height));
                let frames = geometry
                    .tree
                    .link_frames(&moment.joints, base)
                    .map_err(|source| SimError::Motion { robot: id, source })?;
                let capsules = geometry
                    .cones
                    .capsules(&frames, Duration::ZERO)
                    .map_err(|source| SimError::Capsules { robot: id, source })?;
                let seq = self.robots[sender].seq;
                self.robots[sender].seq = seq.wrapping_add(1);
                let published = Event::Published {
                    robot: id,
                    seq,
                    sent_ns: now_ns,
                    state: State {
                        capsules,
                        ..state(&self.robots[sender], moment)
                    },
                };
                emit(published, now_ns);

                let wireless = self.robots[sender].script.wireless;
                let random = &mut self.random;
                let receivers = self.robots.iter_mut().zip(&moments).enumerate();
                receivers
                    .filter(|(receiver, _)| *receiver != sender)
                    .filter(|(_, (simulated, at))| listens_to(scene, simulated, at, moment.cell))
                    .for_each(|(_, (simulated, _))| {
                        let delay_ns = random.within(&delay(wireless || simulated.script.wireless));
                        simulated.neighbors[sender].in_flight.push_back(Sent {
                            seq,
                            sent_ns: now_ns,
                            arrives_ns: now_ns + delay_ns,
                        });
                    });
            }
        }

        let ping = self.tick.is_multiple_of(TICKS_PER_PING);
        if self.tick.is_multiple_of(TICKS_PER_VIEW) {
            let wireless = self
                .robots
                .iter()
                .map(|simulated| simulated.script.wireless)
                .collect::<Vec<_>>();
            let ids = self
                .robots
                .iter()
                .map(|simulated| scene.robots[simulated.scene_index].id)
                .collect::<Vec<_>>();
            let random = &mut self.random;
            self.robots
                .iter_mut()
                .enumerate()
                .for_each(|(viewer, simulated)| {
                    let hold_ns = simulated.hold_ns;
                    let neighbors = simulated.neighbors.iter_mut().enumerate();
                    let entries = neighbors
                        .filter(|(neighbor, _)| *neighbor != viewer)
                        .filter_map(|(neighbor, held)| {
                            if ping || held.round_trip_ns == 0 {
                                let one_way = delay(wireless[viewer] || wireless[neighbor]);
                                held.round_trip_ns =
                                    random.within(&one_way) + random.within(&one_way);
                            }
                            held.receive(now_ns, hold_ns);
                            let state = held.held?;
                            let delay_ns = held.round_trip_ns;
                            Some(ViewEntry {
                                robot: ids[neighbor],
                                seq: state.seq,
                                // The round trip stands in for what a robot does not know of its
                                // neighbor's clock.
                                age_ns: now_ns - state.sent_ns + delay_ns,
                                delay_ns: u32::try_from(delay_ns).unwrap_or(DELAY_UNKNOWN),
                                injected_ns: u32::try_from(hold_ns).unwrap_or(u32::MAX),
                            })
                        })
                        .collect();
                    let view = Event::View {
                        viewer: ids[viewer],
                        entries,
                    };
                    emit(view, now_ns);
                });
        }
        Ok(())
    }
}

impl Neighbor {
    /// Takes up the newest state that has arrived and been held for `hold_ns` by `now_ns`, and
    /// forgets a state nothing has replaced for too long.
    fn receive(&mut self, now_ns: u64, hold_ns: u64) {
        let usable = |sent: &Sent| sent.arrives_ns + hold_ns <= now_ns;
        let newest = self
            .in_flight
            .iter()
            .filter(|sent| usable(sent))
            .max_by_key(|sent| sent.sent_ns);
        if let Some(newest) = newest
            && self.held.is_none_or(|held| held.sent_ns < newest.sent_ns)
        {
            self.held = Some(*newest);
        }
        self.in_flight.retain(|sent| !usable(sent));
        self.held = self
            .held
            .filter(|held| now_ns - held.sent_ns <= hold_ns + FORGOTTEN_AFTER_NS);
    }
}

fn delay(wireless: bool) -> RangeInclusive<u64> {
    match wireless {
        true => WIRELESS_DELAY_NS,
        false => WIRED_DELAY_NS,
    }
}

/// The cell whose centre is nearest `x` along the line of cells.
fn cell_at(scene: &Scene, x: f64) -> Option<u8> {
    scene
        .cells
        .iter()
        .min_by(|a, b| {
            let off = |cell: &crate::bridge::scene::Cell| (f64::from(cell.x) - x).abs();
            off(a).total_cmp(&off(b))
        })
        .map(|cell| cell.id)
}

/// Whether a robot, where it is now, hears states published to `cell`: a fixed robot hears its
/// own cell, and a walking one the cell it is in and the cell ahead.
fn listens_to(scene: &Scene, simulated: &Simulated, at: &Moment, cell: u8) -> bool {
    match simulated.script.base {
        Base::Fixed(_) => scene.robots[simulated.scene_index].cell == cell,
        Base::Patrol { .. } => {
            let x = f64::from(at.pose.x);
            at.cell == cell || cell_at(scene, x + at.heading * LOOK_AHEAD) == Some(cell)
        }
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

    fn within(&mut self, range: &RangeInclusive<u64>) -> u64 {
        range.start() + self.next() % (range.end() - range.start() + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::scene::fixtures::two_spinners;
    use crate::bridge::world::World;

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

    fn run(mut simulation: Simulation, until_ns: u64) -> crate::bridge::frame::Frame {
        let mut world = World::new(two_spinners(), 0);
        simulation
            .advance(until_ns, |event, at_ns| world.apply(event, at_ns))
            .expect("the swing stays within the spinner's limits");
        world.frame(until_ns)
    }

    #[test]
    fn same_seed_gives_the_same_events() {
        let first = events(&mut simulation(5, 1.), 3 * SECOND);
        assert_eq!(first, events(&mut simulation(5, 1.), 3 * SECOND));
        assert_ne!(first, events(&mut simulation(6, 1.), 3 * SECOND));
    }

    #[test]
    fn each_tick_has_truth_and_every_second_a_twin_and_every_fifth_a_view() {
        let events = events(&mut simulation(1, 1.), SECOND - 1);
        let count =
            |wanted: fn(&Event) -> bool| events.iter().filter(|(event, _)| wanted(event)).count();
        assert_eq!(count(|event| matches!(event, Event::Truth { .. })), 200);
        assert_eq!(count(|event| matches!(event, Event::Published { .. })), 100);
        assert_eq!(count(|event| matches!(event, Event::View { .. })), 40);
    }

    #[test]
    fn robots_within_their_caps_never_leave_their_cones() {
        let frame = run(simulation(1, 1.), 60 * SECOND);
        // The first view that holds a state is at tick 5, so the truths of ticks 6 to 6000 are
        // checked: two robots of two links each.
        assert_eq!(frame.metrics.checked, 5995 * 2 * 2);
        assert_eq!(frame.metrics.violations, 0);
        assert_eq!(frame.metrics.centre_line_violations, 0);
        assert_eq!(frame.metrics.unchecked, 0);
        assert_eq!(frame.metrics.invalid, 0);
        assert_eq!(frame.violations, []);
    }

    #[test]
    fn robot_breaking_its_cap_leaves_its_cone_and_is_named() {
        let frame = run(simulation(1, FAULT_SPEED_UP), 60 * SECOND);
        assert_eq!(frame.metrics.checked, 5995 * 2 * 2);
        assert_eq!(frame.metrics.violations, 5389);
        let named = frame
            .violations
            .iter()
            .map(|violation| (violation.viewer, violation.robot, violation.link.as_str()))
            .collect::<Vec<_>>();
        assert_eq!(named, [(1, 2, "arm")]);
    }

    #[test]
    fn injected_delay_makes_every_held_state_that_much_older() {
        let ages = |hold_ms| {
            let mut simulation = simulation(1, 1.);
            assert!(simulation.set_delay(1, hold_ms));
            let events = events(&mut simulation, SECOND);
            let latest = events.iter().rev().find_map(|(event, _)| match event {
                Event::View { viewer: 1, entries } => Some(entries.clone()),
                _ => None,
            });
            let entries = latest.expect("robot 1 produces a view every fifth tick");
            entries
                .iter()
                .map(|entry| {
                    let since_sent = entry.age_ns - u64::from(entry.delay_ns);
                    (entry.robot, since_sent, entry.injected_ns)
                })
                .collect::<Vec<_>>()
        };
        // Twins leave every 20 ms and take under 1 ms: at 1 s the newest is from 980 ms, and
        // the newest that has also been held 100 ms is from 880 ms.
        assert_eq!(ages(0), [(2, 20_000_000, 0)]);
        assert_eq!(ages(100), [(2, 120_000_000, 100_000_000)]);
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
    fn walking_robot_is_heard_by_the_cell_it_is_in_and_hears_the_cell_ahead() {
        use crate::bridge::scene::Cell;
        let mut scene = two_spinners();
        let cell = |id, x| Cell {
            id,
            name: String::new(),
            x,
            y: 0.,
            w: 2.,
            d: 2.,
        };
        scene.cells = vec![cell(0, 0.), cell(1, 3.)];
        scene.robots[1].cell = 1;
        // Robot 1 walks from x = 0 toward robot 2's cell, whose nearer half starts at 1.5 m.
        let walker = Script {
            base: Base::Patrol {
                from_x: 0.,
                to_x: 3.,
                y: -1.,
                speed: 0.5,
                turn_rate: 1.,
            },
            waves: Vec::new(),
            speed_up: 1.,
            wireless: false,
        };
        let scripts = vec![(1, walker), (2, swing(3., 0., 1.))];
        let mut simulation =
            Simulation::new(scene, scripts, 1).expect("both robots are in the scene");
        let events = events(&mut simulation, 4 * SECOND);
        let first_view_with_a_neighbor = |viewer: u32| {
            events.iter().find_map(|(event, at_ns)| match event {
                Event::View {
                    viewer: by,
                    entries,
                } if *by == viewer && !entries.is_empty() => Some(*at_ns),
                _ => None,
            })
        };
        // It hears cell 1 once that is the nearest cell 1 m ahead, at x = 0.5 m; the first
        // twin sent after that has arrived by the view at 1.05 s.
        assert_eq!(first_view_with_a_neighbor(1), Some(1_050_000_000));
        // It publishes to cell 1 once it is in it, at x = 1.5 m, 3 s in.
        assert_eq!(first_view_with_a_neighbor(2), Some(3_050_000_000));
    }

    #[test]
    #[ignore = "needs the robot models: scripts/fetch-models"]
    fn demo_robots_stay_in_their_cones_unless_one_is_faulty() {
        let read = |path: &str| std::fs::read_to_string(path).expect("the models are fetched");
        let scene = Scene::demo(
            &read("models/rebot_arm/urdf/ReBot_Arm_DM.urdf"),
            &read("models/rpo/urdf/rpo.urdf"),
        )
        .expect("the models match their size tables");
        let run = |fault| {
            let mut world = World::new(scene.clone(), 0);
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
        assert_eq!(sound.checked, 1_340_820);
        assert_eq!(
            (
                sound.belief_passed,
                sound.belief_violations,
                sound.belief_uncertain
            ),
            (1_340_820, 0, 0)
        );
        [(1, 15_004, 7008, 4805), (10, 227_146, 184_951, 10_029)]
            .into_iter()
            .for_each(|(fault, cap, belief, uncertain)| {
                let metrics = run(Some(fault));
                assert_eq!(
                    (
                        metrics.violations,
                        metrics.belief_violations,
                        metrics.belief_uncertain
                    ),
                    (cap, belief, uncertain)
                );
            });
    }
}
