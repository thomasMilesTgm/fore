//! Decentralised parcel jobs. Only received owner events can trigger a hand-off.
//! Waypoints are fixed, checked against loaded URDF FK; there is no runtime IK.
use golf::spaces::Isometry3;
use golf::spaces::Rotation3;
use golf::spaces::Vector3;

use crate::joints::Tree;
use crate::motion::Motion;
use crate::wire::BoxEvent;
use crate::wire::BoxPhase;
use crate::wire::Model;
use crate::wire::Pose;

pub const BOX_SIZE: f32 = 0.16;
pub const TRAY_HEIGHT: f32 = 0.75;
pub const CONTACT_TOLERANCE: f64 = 0.001;
// The carrier reaches its clearance stop before this late proximity timer expires.
const YIELD_DISTANCE: f32 = 1.30;
const YIELD_DELAY_NS: u64 = 2_000_000_000;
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
pub const PARK: [f32; 8] = [0., -1.57, -0.1, 0., 0., 0., 0.04, -0.04];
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
        crate::model::JOBS_PLATFORM_HEIGHT + BOX_SIZE / 2.,
    ]
}
pub fn transfer(cell: u8) -> [f32; 3] {
    [
        if cell == 0 { -2.2 } else { 2.2 },
        0.,
        crate::model::JOBS_PLATFORM_HEIGHT + BOX_SIZE / 2.,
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
pub fn human_joints(tree: &Tree, high: bool) -> Vec<f32> {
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
            .expect("jobs humanoid joints");
        q[i] = v;
    }
    q
}
pub fn contact(tree: &Tree, model: Model, pose: Pose, q: &[f32]) -> [f32; 3] {
    let z = if model == Model::Rpo {
        crate::model::RPO.base_height
    } else {
        crate::model::JOBS_PLATFORM_HEIGHT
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
        .expect("contact link");
    let placed = tree
        .placements(
            Isometry3::from_parts(
                Vector3::new(pose.x as f64, pose.y as f64, z as f64),
                Rotation3::from_axis_angle(Vector3::Z, pose.yaw as f64),
            ),
            q,
        )
        .expect("checked jobs waypoint");
    // The humanoid contact is the distal hand tip from the model's link segment,
    // rather than the elbow-yaw origin at the wrist end of the forearm.
    let p = if model == Model::Rpo {
        placed[at].translation + placed[at].rotation * Vector3::new(0.138, -0.005, 0.025)
    } else {
        placed[at].translation
    };
    [p.x as f32, p.y as f32, p.z as f32]
}
pub fn distance(a: [f32; 3], b: [f32; 3]) -> f64 {
    a.iter()
        .zip(b)
        .map(|(a, b)| (f64::from(*a) - f64::from(b)).powi(2))
        .sum::<f64>()
        .sqrt()
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Stage {
    Wait,
    Take,
    Carry,
    Release,
    Retreat,
    Approach,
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
}
impl Job {
    pub fn new(id: u32, tree: &Tree, motion: &mut Motion) -> Self {
        let q = if id == 10 {
            human_joints(tree, true)
        } else {
            PARK.to_vec()
        };
        motion.start_at(base(id), &q);
        if id == 10 {
            motion.enable_target_gait(tree).expect("jobs leg joints");
            motion
                .set_restart_gap(crate::motion::SLOW_DOWN_M)
                .expect("jobs walker restart gap");
        }
        Self {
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
        }
    }
    pub fn event(&self) -> Option<BoxEvent> {
        self.event.filter(|e| e.owner == self.id)
    }
    /// Attach cargo to the actual sampled contact, including the just-completed limited step.
    pub fn sync_holder(&mut self, motion: &Motion) {
        if let Some(e) = self.event.filter(|e| {
            e.owner == self.id && matches!(e.phase, BoxPhase::HeldArm | BoxPhase::HeldHuman)
        }) {
            let model = if self.id == 10 {
                Model::Rpo
            } else {
                Model::RebotArm
            };
            let p = contact(&self.tree, model, motion.pose(), motion.joints());
            if p != e.position {
                self.publish(e.phase, e.cell, p);
            }
        }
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
    fn publish(&mut self, phase: BoxPhase, cell: u8, position: [f32; 3]) {
        self.event = Some(BoxEvent {
            seq: self.event.map_or(1, |e| e.seq + 1),
            owner: self.id,
            phase,
            cell,
            position,
        });
    }
    fn target(&self, m: &mut Motion, q: &[f32]) {
        m.target(base(self.id), q);
    }
    /// Advisory watch selects a retreat, never authorises movement. The changed target is
    /// passed through the ordinary all-neighbour query before its next step.
    pub fn watch(&mut self, now: u64, answer: crate::local::Answer) {
        if self.id == 10 || self.id % 2 == 0 {
            return;
        }
        let near = match answer {
            crate::local::Answer::Measured {
                watched_pose: Some(p),
                ..
            } => (p.x - base(self.id).x).hypot(p.y) < YIELD_DISTANCE,
            _ => false,
        };
        if near {
            let since = *self.yield_since.get_or_insert(now);
            if now.saturating_sub(since) >= YIELD_DELAY_NS {
                self.yielded = true;
            }
        } else {
            self.yield_since = None;
            self.yielded = false;
        }
    }
    /// Update from actual arrival, never from elapsed nominal move time.
    pub fn update(&mut self, m: &mut Motion, dt_ns: u64, speed: f64) {
        if self.id == 10 {
            self.human(m);
            return;
        }
        let cell = ((self.id - 1) / 2) as u8;
        let first = self.id % 2 == 1;
        let arrived = m.arrived();
        let e = self.event;
        match self.stage {
            Stage::Wait => {
                if first {
                    if self.yielded {
                        self.target(m, &READY);
                    } else {
                        self.target(m, &REACH);
                    }
                    // Once placed, request the pick even while the visitor is nearby.
                    // Its ordinary clearance answer holds it until the visitor steps off.
                    if e.is_some_and(|e| e.cell == cell && e.phase == BoxPhase::Pick) {
                        self.stage = Stage::Take;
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
                        contact(&self.tree, Model::RebotArm, m.pose(), m.joints()),
                        if first { pick(cell) } else { transfer(cell) },
                    ) < CONTACT_TOLERANCE
                {
                    if first {
                        self.publish(
                            BoxPhase::HeldArm,
                            cell,
                            contact(&self.tree, Model::RebotArm, m.pose(), m.joints()),
                        );
                        self.target(m, &TRANSFER);
                        self.stage = Stage::Carry;
                    } else {
                        self.publish(BoxPhase::Falling, cell, transfer(cell));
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
                    contact(&self.tree, Model::RebotArm, m.pose(), m.joints()),
                );
                if arrived {
                    self.publish(
                        BoxPhase::Transfer,
                        cell,
                        contact(&self.tree, Model::RebotArm, m.pose(), m.joints()),
                    );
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
                self.fall_s += (dt_ns.min(crate::motion::MAX_STEP_NS) as f64 / 1e9) * speed;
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
                );
                if t == 1. {
                    self.stage = Stage::Retreat;
                }
            }
            _ => unreachable!(),
        }
    }
    fn human(&mut self, m: &mut Motion) {
        let high = human_joints(&self.tree, true);
        let low = human_joints(&self.tree, false);
        let arrived = m.arrived();
        if self
            .event
            .is_some_and(|e| e.owner == 10 && e.phase == BoxPhase::HeldHuman)
        {
            self.publish(
                BoxPhase::HeldHuman,
                self.source,
                contact(&self.tree, Model::Rpo, m.pose(), m.joints()),
            );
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
                    m.target(stance(tray(self.source)), &low);
                    self.stage = Stage::Take;
                }
            }
            Stage::Take => {
                if arrived {
                    let p = contact(&self.tree, Model::Rpo, m.pose(), m.joints());
                    if distance(p, tray(self.source)) < CONTACT_TOLERANCE {
                        self.publish(BoxPhase::HeldHuman, self.source, p);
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
                    m.target(stance(pick(1 - self.source)), &high);
                    self.stage = Stage::Place;
                }
            }
            Stage::Place => {
                if arrived {
                    let p = contact(&self.tree, Model::Rpo, m.pose(), m.joints());
                    if distance(p, pick(1 - self.source)) < CONTACT_TOLERANCE {
                        self.publish(BoxPhase::Pick, 1 - self.source, p);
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
            _ => unreachable!(),
        }
    }
}

/// Static surroundings are presentation only, like the floor; robot claims exclude them.
#[cfg(feature = "bridge")]
pub fn fixtures() -> Vec<crate::bridge::frame::Fixture> {
    let mut out = Vec::new();
    for cell in 0..2 {
        let h = crate::model::JOBS_PLATFORM_HEIGHT;
        out.push(crate::bridge::frame::Fixture {
            name: "platform",
            centre: [transfer(cell)[0], 0., h / 2.],
            size: [1.4, 0.6, h],
        });
        out.push(crate::bridge::frame::Fixture {
            name: "pick ledge",
            centre: [pick(cell)[0], -0.5, h - 0.04],
            size: [0.32, 0.56, 0.08],
        });
        out.push(crate::bridge::frame::Fixture {
            name: "collection tray",
            centre: [tray(cell)[0], -0.65, TRAY_HEIGHT / 2.],
            size: [0.42, 0.42, TRAY_HEIGHT],
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contact_requires_actual_arrival_and_stale_events_cannot_reclaim_cargo() {
        let tree = Tree::from_urdf(crate::cells::ARM_URDF).unwrap();
        let mut motion = Motion::new(Model::RebotArm, &tree, base(1), "still", 0, 1.).unwrap();
        let mut job = Job::new(1, &tree, &mut motion);
        for _ in 0..500 {
            job.update(&mut motion, 10_000_000, 0.);
            motion.step(10_000_000, 0.);
            assert_eq!(job.event().unwrap().phase, BoxPhase::Pick);
            assert_eq!(motion.joints(), PARK);
        }
        for _ in 0..500 {
            job.update(&mut motion, 10_000_000, 1.);
            motion.step(10_000_000, 1.);
            job.sync_holder(&motion);
            tree.check_positions(motion.joints()).unwrap();
            if let Some(e) = job.event().filter(|e| e.phase == BoxPhase::HeldArm) {
                assert_eq!(
                    e.position,
                    contact(&tree, Model::RebotArm, motion.pose(), motion.joints())
                );
            }
        }
        assert!(job.event().unwrap().seq > 1);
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
