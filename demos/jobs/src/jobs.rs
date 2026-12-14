//! Decentralised parcel jobs. Only received owner events can trigger a hand-off.
//! Waypoints are fixed, checked against loaded URDF FK; there is no runtime IK.
use fore::joints::Tree;
use fore::wire::BoxEvent;
use fore::wire::BoxPhase;
use fore::wire::Model;
use fore::wire::Pose;
use fore_figure8::motion::Motion;
use golf::spaces::Isometry3;
use golf::spaces::Rotation3;
use golf::spaces::Vector3;

#[derive(Debug, thiserror::Error)]
pub enum JobError {
    #[error("jobs model is missing {0}")]
    Missing(&'static str),
    #[error("jobs contact kinematics: {0}")]
    Kinematics(#[from] fore::joints::KinematicsError),
    #[error("jobs controller setup: {0}")]
    Motion(#[from] fore_figure8::motion::MotionError),
    #[error("jobs robot id {0} must be 1, 2, 3, 4 or 10")]
    Identity(u32),
    #[error("jobs cargo event sequence is exhausted")]
    Sequence,
    #[error("robot {0} entered an incompatible job stage")]
    Stage(u32),
}

pub const BOX_SIZE: f32 = 0.16;
pub const TRAY_HEIGHT: f32 = 0.75;
// One millimetre covers rounded scripted FK targets, below the 5 mm grasp acceptance.
pub const CONTACT_TOLERANCE: f64 = 0.001;
// Let the incoming carrier stop visibly before retreating. Keep extra stand-off
// so fresh future cones separate before a retreat certificate is needed.
// Separate approach and departure thresholds prevent advisory chatter.
// Include the slow-zone reserve: a conservatively stopped courier may never
// reach the nominal 1.25 m trigger. The two-second dwell still makes the stop visible.
const YIELD_DISTANCE: f32 = 1.25 + fore_figure8::motion::SLOW_DOWN_M;
const YIELD_RESET_DISTANCE: f32 = 1.50;
const YIELD_DELAY_NS: u64 = 2_000_000_000;
// The courier gives the arm another 100 mm to retreat without overlapping its
// future cone. This only tightens the normal policy; the arm's limits are unchanged.
const HUMAN_STOP_GAP_M: f32 = 0.15;
const HUMAN_RESTART_GAP_M: f32 = 0.25;
// 0.1 mrad is below 0.1 mm at this arm's reach, well below the clearance reserve.
// Advance only intermediate targets: never snap a joint or relax contact arrival.
const INTERMEDIATE_JOINT_TOLERANCE: f32 = 0.0001;
pub const PICK: [f32; 8] = [
    -1.6099274, -2.3790981, -1.828954, 0.1118841, -0.1395662, -1.7622307, 0.04, -0.04,
];
// Anticipatory reach above and just beyond the pick spot, in the incoming carrier's way.
pub const REACH: [f32; 8] = [
    -1.6099274, -2.3790981, -2.128954, 0.1118841, -0.1395662, -1.7622307, 0.04, -0.04,
];
// Turn the waiting reach aside without folding all the way back to PARK.
pub const READY: [f32; 8] = [
    -0.95, -2.3790981, -2.128954, 0.1118841, -0.1395662, -1.7622307, 0.04, -0.04,
];
pub const TRANSFER: [f32; 8] = [
    -0.1693284, -2.0409371, -0.7837739, -0.9230772, -0.4774527, 1.6541651, 0.04, -0.04,
];
// Upright park clears the platform and keeps the two arms' cones separated.
pub const PARK: [f32; 8] = [0., 0., 0., 0., 0., 0., 0.04, -0.04];
pub const LOW: [f32; 5] = [-0.7361826, -0.0726721, -0.1646495, 0.9343663, 0.7464989];
pub const HIGH: [f32; 5] = [-1.6279109, 0.1488712, 0.3876595, 0.6630362, 1.0589984];

pub fn base(id: u32) -> Pose {
    let (x, yaw) = match id {
        1 => (-2.7, 0.),
        2 => (-1.7, std::f32::consts::PI),
        3 => (1.7, 0.),
        4 => (2.7, std::f32::consts::PI),
        _ => (0., std::f32::consts::FRAC_PI_2),
    };
    Pose {
        x,
        y: if id == 10 { -1.6 } else { 0. },
        yaw,
    }
}
pub fn pick(cell: u8) -> [f32; 3] {
    [
        base(1 + 2 * u32::from(cell)).x,
        -0.65,
        fore_jobs::PLATFORM_HEIGHT + BOX_SIZE / 2.,
    ]
}
pub fn transfer(cell: u8) -> [f32; 3] {
    [
        if cell == 0 { -2.2 } else { 2.2 },
        0.,
        fore_jobs::PLATFORM_HEIGHT + BOX_SIZE / 2.,
    ]
}
pub fn tray(cell: u8) -> [f32; 3] {
    [
        base(2 + 2 * u32::from(cell)).x,
        -0.65,
        TRAY_HEIGHT + BOX_SIZE / 2.,
    ]
}
pub fn stance(spot: [f32; 3]) -> Pose {
    Pose {
        x: spot[0] + 0.15,
        y: spot[1] - 0.32,
        yaw: std::f32::consts::FRAC_PI_2,
    }
}
pub fn human_joints(tree: &Tree, high: bool) -> Result<Vec<f32>, JobError> {
    let mut q = vec![0.; tree.joint_count()];
    for (name, v) in [
        "left_arm_pitch_joint",
        "left_arm_roll_joint",
        "left_arm_yaw_joint",
        "left_elbow_pitch_joint",
        "left_elbow_yaw_joint",
    ]
    .iter()
    .zip(if high { HIGH } else { LOW })
    {
        let i = tree
            .moving_joints()
            .iter()
            .position(|(j, _)| j.name == *name)
            .ok_or(JobError::Missing(name))?;
        q[i] = v;
    }
    Ok(q)
}
pub fn contact(tree: &Tree, model: Model, pose: Pose, q: &[f32]) -> Result<[f32; 3], JobError> {
    let z = if model == Model::Rpo {
        fore::model::RPO.base_height
    } else {
        fore_jobs::PLATFORM_HEIGHT
    };
    let link = if model == Model::Rpo {
        "left_elbow_yaw_link"
    } else {
        "end_link"
    };
    let at = tree
        .links()
        .iter()
        .position(|l| l.name == link)
        .ok_or(JobError::Missing(link))?;
    let placed = tree.placements(
        Isometry3::from_parts(
            Vector3::new(pose.x as f64, pose.y as f64, z as f64),
            Rotation3::from_axis_angle(Vector3::Z, pose.yaw as f64),
        ),
        q,
    )?;
    // The humanoid contact is the distal hand tip from the model's link segment,
    // rather than the elbow-yaw origin at the wrist end of the forearm.
    let p = if model == Model::Rpo {
        placed[at].translation + placed[at].rotation * Vector3::new(0.138, -0.005, 0.025)
    } else {
        placed[at].translation
    };
    Ok([p.x as f32, p.y as f32, p.z as f32])
}
pub fn distance(a: [f32; 3], b: [f32; 3]) -> f64 {
    a.iter()
        .zip(b)
        .map(|(a, b)| (f64::from(*a) - f64::from(b)).powi(2))
        .sum::<f64>()
        .sqrt()
}

// Each segment is the reversible, rate-limited PARK departure. Breakpoints occur
// when a joint reaches its endpoint; reversing only the endpoint target is unsafe.
fn arm_corridor(q: &[f32], rates: &[f64]) -> Vec<Vec<f32>> {
    let mut times = std::iter::once(0.)
        .chain(
            q.iter()
                .zip(PARK)
                .zip(rates)
                .map(|((goal, park), rate)| f64::from((*goal - park).abs()) / rate),
        )
        .collect::<Vec<_>>();
    times.sort_by(f64::total_cmp);
    times.dedup();
    times
        .into_iter()
        .map(|t| {
            q.iter()
                .zip(PARK)
                .zip(rates)
                .map(|((goal, park), rate)| {
                    park + (*goal - park).signum() * ((*goal - park).abs().min((rate * t) as f32))
                })
                .collect()
        })
        .collect()
}

pub fn arm_route(from: &[f32], to: &[f32], rates: &[f64]) -> Vec<Vec<f32>> {
    if (from == REACH && to == READY) || (from == READY && to == REACH) {
        // Keep the lifted posture while turning aside; the midpoint also goes
        // through the ordinary plan query before the remaining half-turn.
        return vec![
            from.iter().zip(to).map(|(a, b)| (a + b) / 2.).collect(),
            to.to_vec(),
        ];
    }
    let mut route = arm_corridor(from, rates);
    route.reverse();
    route.extend(arm_corridor(to, rates));
    route
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Stage {
    Wait,
    Take,
    Carry,
    Release,
    Retreat,
    Approach,
    AlignTray,
    AlignPick,
    Lift,
    Across,
    Place,
    Fall,
}

pub struct Job {
    id: u32,
    tree: Tree,
    event: Option<BoxEvent>,
    stage: Stage,
    source: u8,
    fall_s: f64,
    yield_since: Option<u64>,
    yielded: bool,
    route: std::collections::VecDeque<Vec<f32>>,
    destination: Vec<f32>,
}
impl Job {
    pub fn new(id: u32, tree: &Tree, motion: &mut Motion) -> Result<Self, JobError> {
        if ![1, 2, 3, 4, 10].contains(&id) {
            return Err(JobError::Identity(id));
        }
        let q = if id == 10 {
            human_joints(tree, true)?
        } else {
            PARK.to_vec()
        };
        tree.check_positions(&q)?;
        motion.start_at(base(id), &q);
        if id == 10 {
            motion.enable_target_gait(tree)?;
            motion.set_restart_gap(fore_figure8::motion::SLOW_DOWN_M)?;
        }
        Ok(Self {
            id,
            tree: tree.clone(),
            event: if id == 1 {
                Some(BoxEvent {
                    seq: 1,
                    owner: 1,
                    phase: BoxPhase::Pick,
                    cell: 0,
                    position: pick(0),
                })
            } else {
                None
            },
            stage: Stage::Wait,
            source: 0,
            fall_s: 0.,
            yield_since: None,
            yielded: false,
            route: Default::default(),
            destination: PARK.to_vec(),
        })
    }
    pub fn event(&self) -> Option<BoxEvent> {
        self.event.filter(|e| e.owner == self.id)
    }
    /// Attach cargo to the actual sampled contact, including the just-completed limited step.
    pub fn sync_holder(&mut self, motion: &Motion) -> Result<(), JobError> {
        if let Some(e) = self.event.filter(|e| {
            e.owner == self.id && matches!(e.phase, BoxPhase::HeldArm | BoxPhase::HeldHuman)
        }) {
            let model = if self.id == 10 {
                Model::Rpo
            } else {
                Model::RebotArm
            };
            let p = contact(&self.tree, model, motion.pose(), motion.joints())?;
            if p != e.position {
                self.publish(e.phase, e.cell, p)?;
            }
        }
        Ok(())
    }
    pub fn known(&self) -> Option<BoxEvent> {
        self.event
    }
    pub fn receive(&mut self, sender: u32, event: Option<BoxEvent>) {
        if let Some(e) = event
            .filter(|e| e.owner == sender && e.check().is_ok() && e.newer_than(self.event.as_ref()))
        {
            self.event = Some(e);
        }
    }
    fn publish(&mut self, phase: BoxPhase, cell: u8, position: [f32; 3]) -> Result<(), JobError> {
        self.event = Some(BoxEvent {
            seq: self
                .event
                .map_or(Some(1), |e| e.seq.checked_add(1))
                .ok_or(JobError::Sequence)?,
            owner: self.id,
            phase,
            cell,
            position,
        });
        Ok(())
    }
    fn target(&mut self, m: &mut Motion, q: &[f32]) {
        if self.destination == q {
            return;
        }
        if self.destination == REACH && q == READY {
            // A blocked reach cannot be required to arrive before it can yield.
            // Turn aside at the current elevation before completing READY.
            let mut aside = m.joints().to_vec();
            aside[0] = READY[0];
            let mut middle = aside.clone();
            middle[0] = (m.joints()[0] + READY[0]) / 2.;
            self.route = [middle, aside, READY.to_vec()].into();
        } else {
            if !self.route.is_empty() || !m.arrived() {
                return;
            }
            self.route = arm_route(m.joints(), q, &m.rate_caps()).into();
        }
        self.destination = q.to_vec();
        if let Some(next) = self.route.pop_front() {
            m.target(base(self.id), &next);
        }
    }
    /// Advisory watch selects a retreat, never authorises movement. The changed target is
    /// passed through the ordinary all-neighbour query before its next step.
    pub fn watch(&mut self, now: u64, answer: fore::local::Answer) {
        if self.id == 10 || self.id % 2 == 0 {
            return;
        }
        let fore::local::Answer::Measured {
            watched_pose: Some(p),
            ..
        } = answer
        else {
            // Missing advice is not evidence that the carrier has stepped away.
            return;
        };
        let distance = (p.x - base(self.id).x).hypot(p.y);
        if distance < YIELD_DISTANCE {
            let since = *self.yield_since.get_or_insert(now);
            if now.saturating_sub(since) >= YIELD_DELAY_NS {
                self.yielded = true;
            }
        } else if distance > YIELD_RESET_DISTANCE {
            self.yield_since = None;
            self.yielded = false;
        }
    }
    pub fn update(&mut self, m: &mut Motion, dt_ns: u64, speed: f64) -> Result<(), JobError> {
        if self.id == 10 {
            return self.human(m);
        }
        let cell = ((self.id - 1) / 2) as u8;
        let first = self.id % 2 == 1;
        if m.near_target(INTERMEDIATE_JOINT_TOLERANCE)
            && let Some(next) = self.route.pop_front()
        {
            m.target(base(self.id), &next);
        }
        let arrived = m.arrived() && self.route.is_empty();
        let e = self.event;
        match self.stage {
            Stage::Wait => {
                if first {
                    // Existing cargo takes priority over the anticipatory reach.
                    if e.is_some_and(|e| e.cell == cell && e.phase == BoxPhase::Pick) {
                        self.target(m, &PICK);
                        self.stage = Stage::Take;
                    } else if self.yielded {
                        self.target(m, &READY);
                    } else {
                        self.target(m, &REACH);
                    }
                } else {
                    self.target(m, &PARK);
                    if e.is_some_and(|e| e.cell == cell && e.phase == BoxPhase::Transfer) {
                        self.target(m, &TRANSFER);
                        self.stage = Stage::Take;
                    }
                }
            }
            Stage::Take => {
                self.target(m, if first { &PICK } else { &TRANSFER });
                if arrived
                    && distance(
                        contact(&self.tree, Model::RebotArm, m.pose(), m.joints())?,
                        if first { pick(cell) } else { transfer(cell) },
                    ) < CONTACT_TOLERANCE
                {
                    if first {
                        self.publish(
                            BoxPhase::HeldArm,
                            cell,
                            contact(&self.tree, Model::RebotArm, m.pose(), m.joints())?,
                        )?;
                        self.target(m, &TRANSFER);
                        self.stage = Stage::Carry;
                    } else {
                        self.publish(BoxPhase::Falling, cell, transfer(cell))?;
                        self.fall_s = 0.;
                        self.stage = Stage::Fall;
                        self.target(m, &PARK);
                    }
                }
            }
            Stage::Carry => {
                self.publish(
                    BoxPhase::HeldArm,
                    cell,
                    contact(&self.tree, Model::RebotArm, m.pose(), m.joints())?,
                )?;
                if arrived {
                    self.publish(
                        BoxPhase::Transfer,
                        cell,
                        contact(&self.tree, Model::RebotArm, m.pose(), m.joints())?,
                    )?;
                    self.target(m, &PARK);
                    self.stage = Stage::Retreat;
                }
            }
            Stage::Retreat => {
                if arrived {
                    self.stage = Stage::Wait;
                }
            }
            Stage::Fall => {
                self.fall_s += (dt_ns.min(fore_figure8::motion::MAX_STEP_NS) as f64 / 1e9) * speed;
                let t = (self.fall_s / 0.8).min(1.) as f32;
                let a = transfer(cell);
                let b = tray(cell);
                let p = [
                    a[0] + (b[0] - a[0]) * t,
                    a[1] + (b[1] - a[1]) * t,
                    a[2] + (b[2] - a[2]) * ((t - 0.6) / 0.4).max(0.).powi(2),
                ];
                self.publish(
                    if t == 1. {
                        BoxPhase::Tray
                    } else {
                        BoxPhase::Falling
                    },
                    cell,
                    p,
                )?;
                if t == 1. {
                    self.stage = Stage::Retreat;
                }
            }
            _ => return Err(JobError::Stage(self.id)),
        }
        Ok(())
    }
    fn human(&mut self, m: &mut Motion) -> Result<(), JobError> {
        // Reserve retreat room on the incoming approach. Once past that corridor,
        // use the ordinary clearance policy for precise placement and withdrawal.
        // The extra reserve never grants motion that the ordinary query refuses.
        let incoming = self.stage == Stage::Place && m.pose().y < -1.10;
        m.set_stop_gap(if incoming {
            HUMAN_STOP_GAP_M
        } else {
            fore_figure8::motion::MARGIN_M
        })?;
        m.set_restart_gap(if incoming {
            HUMAN_RESTART_GAP_M
        } else {
            fore_figure8::motion::SLOW_DOWN_M
        })?;
        let high = human_joints(&self.tree, true)?;
        let low = human_joints(&self.tree, false)?;
        let arrived = m.arrived();
        if self
            .event
            .is_some_and(|e| e.owner == 10 && e.phase == BoxPhase::HeldHuman)
        {
            self.publish(
                BoxPhase::HeldHuman,
                self.source,
                contact(&self.tree, Model::Rpo, m.pose(), m.joints())?,
            )?;
        }
        match self.stage {
            Stage::Wait => {
                if let Some(e) = self.event.filter(|e| e.phase == BoxPhase::Tray) {
                    self.source = e.cell;
                    let mut p = stance(tray(self.source));
                    p.y = -1.6;
                    p.yaw = if p.x < m.pose().x {
                        std::f32::consts::PI
                    } else {
                        0.
                    };
                    m.target(p, &low);
                    self.stage = Stage::Approach;
                }
            }
            Stage::Approach => {
                if arrived {
                    let mut p = m.pose();
                    p.yaw = std::f32::consts::FRAC_PI_2;
                    m.target(p, &low);
                    self.stage = Stage::AlignTray;
                }
            }
            Stage::AlignTray => {
                if arrived {
                    m.target(stance(tray(self.source)), &low);
                    self.stage = Stage::Take;
                }
            }
            Stage::Take => {
                if arrived {
                    let p = contact(&self.tree, Model::Rpo, m.pose(), m.joints())?;
                    if distance(p, tray(self.source)) < CONTACT_TOLERANCE {
                        self.publish(BoxPhase::HeldHuman, self.source, p)?;
                        m.target(m.pose(), &high);
                        self.stage = Stage::Lift;
                    }
                }
            }
            Stage::Lift => {
                if arrived {
                    let mut p = m.pose();
                    p.y = -1.6;
                    m.target(p, &high);
                    self.stage = Stage::Carry;
                }
            }
            Stage::Carry => {
                if arrived {
                    let mut p = stance(pick(1 - self.source));
                    p.y = -1.6;
                    p.yaw = if p.x < m.pose().x {
                        std::f32::consts::PI
                    } else {
                        0.
                    };
                    m.target(p, &high);
                    self.stage = Stage::Across;
                }
            }
            Stage::Across => {
                if arrived {
                    let mut p = m.pose();
                    p.yaw = std::f32::consts::FRAC_PI_2;
                    m.target(p, &high);
                    self.stage = Stage::AlignPick;
                }
            }
            Stage::AlignPick => {
                if arrived {
                    m.target(stance(pick(1 - self.source)), &high);
                    self.stage = Stage::Place;
                }
            }
            Stage::Place => {
                if arrived {
                    let p = contact(&self.tree, Model::Rpo, m.pose(), m.joints())?;
                    if distance(p, pick(1 - self.source)) < CONTACT_TOLERANCE {
                        self.publish(BoxPhase::Pick, 1 - self.source, p)?;
                        let mut p = m.pose();
                        p.y = -1.6;
                        m.target(p, &high);
                        self.stage = Stage::Release;
                    }
                }
            }
            Stage::Release => {
                if arrived {
                    self.stage = Stage::Wait;
                }
            }
            _ => return Err(JobError::Stage(self.id)),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blocked_reach_can_select_its_yield_before_arriving() -> Result<(), JobError> {
        let tree = Tree::from_urdf(fore::cells::ARM_URDF)?;
        let mut motion = Motion::new(Model::RebotArm, &tree, base(3), "still", 0, 1.)?;
        let mut job = Job::new(3, &tree, &mut motion)?;
        for _ in 0..60 {
            job.update(&mut motion, 10_000_000, 1.)?;
            motion.step(10_000_000, 1.);
        }
        assert_eq!(job.destination, REACH);
        assert!(!motion.arrived());
        let before = motion.joints().to_vec();
        job.target(&mut motion, &READY);
        assert_eq!(job.destination, READY);
        // The first retreat only turns the base; other joints retain their elevation.
        assert_eq!(&motion.plan()[1..], &before[1..]);
        Ok(())
    }

    #[test]
    fn stopped_courier_outside_nominal_trigger_still_requests_yield() -> Result<(), JobError> {
        let tree = Tree::from_urdf(fore::cells::ARM_URDF)?;
        let mut motion = Motion::new(Model::RebotArm, &tree, base(1), "still", 0, 1.)?;
        let mut job = Job::new(1, &tree, &mut motion)?;
        let stopped = fore::local::Answer::Measured {
            gap_m: 0.04,
            neighbour: 10,
            neighbour_age_ns: 30_000_000,
            retreat_gain_m: 0.,
            watched_pose: Some(Pose {
                x: base(1).x + 0.15,
                y: -1.25,
                yaw: 0.,
            }),
        };
        job.watch(1, stopped);
        job.watch(YIELD_DELAY_NS, stopped);
        assert!(!job.yielded);
        job.watch(YIELD_DELAY_NS + 1, stopped);
        assert!(job.yielded);
        Ok(())
    }

    #[test]
    fn retreat_midpoint_roundoff_does_not_stall_the_remaining_plan() -> Result<(), JobError> {
        let tree = Tree::from_urdf(fore::cells::ARM_URDF)?;
        let mut motion = Motion::new(Model::RebotArm, &tree, base(3), "still", 0, 1.)?;
        let mut job = Job::new(3, &tree, &mut motion)?;
        motion.start_at(base(3), &REACH);
        job.destination = REACH.to_vec();
        job.yielded = true;
        job.target(&mut motion, &READY);
        let mut midpoint = REACH;
        midpoint[0] = (REACH[0] + READY[0]) / 2.;
        let mut short = midpoint;
        short[0] -= 0.000001;
        motion.start_at(base(3), &short);
        motion.target(base(3), &midpoint);
        assert!(!motion.arrived());
        job.update(&mut motion, 10_000_000, 0.)?;
        assert_eq!(
            motion.joints(),
            short,
            "selecting a target never snaps the joints"
        );
        assert!(motion.plan()[0] > midpoint[0] + 0.001);
        Ok(())
    }

    #[test]
    fn contact_requires_actual_arrival_and_stale_events_cannot_reclaim_cargo() {
        let tree = Tree::from_urdf(fore::cells::ARM_URDF).expect("valid jobs test fixture");
        let mut motion = Motion::new(Model::RebotArm, &tree, base(1), "still", 0, 1.)
            .expect("valid jobs test fixture");
        let mut job = Job::new(1, &tree, &mut motion).expect("valid jobs test fixture");
        for _ in 0..500 {
            job.update(&mut motion, 10_000_000, 0.)
                .expect("valid jobs test fixture");
            motion.step(10_000_000, 0.);
            assert_eq!(
                job.event().expect("valid jobs test fixture").phase,
                BoxPhase::Pick
            );
            assert_eq!(motion.joints(), PARK);
        }
        for _ in 0..1500 {
            job.update(&mut motion, 10_000_000, 1.)
                .expect("valid jobs test fixture");
            motion.step(10_000_000, 1.);
            job.sync_holder(&motion).expect("valid jobs test fixture");
            tree.check_positions(motion.joints())
                .expect("valid jobs test fixture");
            if let Some(e) = job.event().filter(|e| e.phase == BoxPhase::HeldArm) {
                assert_eq!(
                    e.position,
                    contact(&tree, Model::RebotArm, motion.pose(), motion.joints())
                        .expect("valid jobs test fixture")
                );
            }
        }
        assert!(job.event().expect("valid jobs test fixture").seq > 1);
        let incoming = BoxEvent {
            seq: 10000,
            owner: 10,
            phase: BoxPhase::HeldHuman,
            cell: 1,
            position: tray(1),
        };
        job.receive(2, Some(incoming));
        assert!(job.event().is_some(), "non-owner cannot publish");
        job.receive(10, Some(incoming));
        assert_eq!(job.known(), Some(incoming));
        assert_eq!(job.event(), None, "old owner stops publishing");
        job.receive(
            1,
            Some(BoxEvent {
                seq: 1,
                owner: 1,
                phase: BoxPhase::Pick,
                cell: 0,
                position: pick(0),
            }),
        );
        assert_eq!(job.known(), Some(incoming));
    }
}
