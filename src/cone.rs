//! Capsules from a pose, how fast each can move, how they grow with age, and the gap between two
//! sets.
//!
//! Every link of a robot gets one capsule, in the order of [`Tree::links`], the root included. A
//! link's segment starts at the link's origin, which is where its joint is, and is fixed in the
//! link's frame, so a radius measured once covers the link in every pose.

use std::time::Duration;

use golf::spaces::Isometry3;
use golf::spaces::Vector3;
use golf::spaces::segment_distance;
use golf::spaces::segments_nearest;

use crate::bounds::Capsule;
use crate::kinematics::Joint;
use crate::kinematics::Motion;
use crate::kinematics::MotionKind;
use crate::kinematics::Tree;
use crate::kinematics::f32_at_least;
use crate::kinematics::f32_at_most;
use crate::wire::Model;

/// The farthest from the world's origin, along each axis, that a capsule's segment ends, in
/// metres.
pub const MAX_COORDINATE: f64 = 16.;

/// Added to every capsule's radius for the rounding between a link and its capsule, in metres.
///
/// Rounding to `f32` moves a segment end within [`MAX_COORDINATE`] by at most 2⁻²¹ m along each
/// axis, which is √3 × 2⁻²¹ m, or 0.83 µm, in all. The other 0.13 µm of this covers the tables'
/// decimal radii read as `f32` and the `f64` arithmetic of the frames and of [`gap`].
const ROUNDING_ALLOWANCE: f64 = 1. / 1_048_576.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LinkSize {
    pub link: &'static str,
    /// The farthest any point of the link's meshes is from its segment, in metres.
    pub radius: f32,
    /// The farthest any point of the link's meshes is from the link's origin, in metres.
    pub extent: f32,
    /// Where the segment ends, in the link's frame, for a link with no child joint to end it.
    pub tip: Option<[f32; 3]>,
}

impl LinkSize {
    pub const fn new(link: &'static str, radius: f32, extent: f32, tip: Option<[f32; 3]>) -> Self {
        Self {
            link,
            radius,
            extent,
            tip,
        }
    }
}

/// How big a model is. `examples/link_radii.rs` measures one from the model's URDF and meshes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sizes {
    /// How far the root link's origin is above the floor with every joint at zero, in metres.
    pub base_height: f32,
    pub links: &'static [LinkSize],
}

impl Sizes {
    pub fn of(model: Model) -> &'static Self {
        match model {
            Model::RebotArm => &REBOT_ARM,
            Model::Rpo => &RPO,
        }
    }
}

/// From `cargo run --example link_radii -- models/rebot_arm/urdf/ReBot_Arm_DM.urdf`.
pub const REBOT_ARM: Sizes = Sizes {
    base_height: 0.,
    links: &[
        LinkSize::new("base_link", 0.118, 0.119, None),
        LinkSize::new("link1", 0.076, 0.096, None),
        LinkSize::new("link2", 0.071, 0.300, None),
        LinkSize::new("link3", 0.103, 0.284, None),
        LinkSize::new("link4", 0.069, 0.152, None),
        LinkSize::new("link5", 0.074, 0.086, None),
        LinkSize::new("link6", 0.039, 0.060, None),
        LinkSize::new("end_link", 0.139, 0.139, None),
        LinkSize::new(
            "finger_left_link",
            0.076,
            0.108,
            Some([-0.089, -0.059, 0.018]),
        ),
        LinkSize::new(
            "finger_right_link",
            0.076,
            0.108,
            Some([-0.089, 0.059, -0.018]),
        ),
    ],
};

/// From `cargo run --example link_radii -- models/rpo/urdf/rpo.urdf`.
#[expect(
    clippy::approx_constant,
    reason = "0.318 m is a measured length, not 1/π"
)]
pub const RPO: Sizes = Sizes {
    base_height: 0.754,
    links: &[
        LinkSize::new("base_link", 0.144, 0.167, None),
        LinkSize::new("left_thigh_yaw_link", 0.077, 0.136, None),
        LinkSize::new("left_thigh_roll_link", 0.077, 0.135, None),
        LinkSize::new("left_thigh_pitch_link", 0.076, 0.318, None),
        LinkSize::new("left_knee_link", 0.057, 0.315, None),
        LinkSize::new("left_ankle_pitch_link", 0.022, 0.022, None),
        LinkSize::new(
            "left_ankle_roll_link",
            0.071,
            0.114,
            Some([0.104, 0.006, -0.045]),
        ),
        LinkSize::new("right_thigh_yaw_link", 0.076, 0.136, None),
        LinkSize::new("right_thigh_roll_link", 0.077, 0.136, None),
        LinkSize::new("right_thigh_pitch_link", 0.076, 0.318, None),
        LinkSize::new("right_knee_link", 0.057, 0.315, None),
        LinkSize::new("right_ankle_pitch_link", 0.022, 0.022, None),
        LinkSize::new(
            "right_ankle_roll_link",
            0.071,
            0.114,
            Some([0.104, 0.006, -0.045]),
        ),
        LinkSize::new("torso_link", 0.145, 0.279, None),
        LinkSize::new("left_arm_pitch_link", 0.064, 0.093, None),
        LinkSize::new("left_arm_roll_link", 0.029, 0.064, None),
        LinkSize::new("left_arm_yaw_link", 0.064, 0.221, None),
        LinkSize::new("left_elbow_pitch_link", 0.029, 0.064, None),
        LinkSize::new(
            "left_elbow_yaw_link",
            0.054,
            0.141,
            Some([0.138, -0.005, 0.025]),
        ),
        LinkSize::new("right_arm_pitch_link", 0.064, 0.093, None),
        LinkSize::new("right_arm_roll_link", 0.029, 0.064, None),
        LinkSize::new("right_arm_yaw_link", 0.064, 0.221, None),
        LinkSize::new("right_elbow_pitch_link", 0.029, 0.064, None),
        LinkSize::new(
            "right_elbow_yaw_link",
            0.054,
            0.141,
            Some([0.138, -0.005, -0.025]),
        ),
    ],
};

/// The fastest the reBot arm's controller turns a joint, in radians per second.
pub const REBOT_ARM_JOINT_RATE: f64 = 1.;
/// The fastest the humanoid's controller turns a joint, in radians per second.
pub const RPO_JOINT_RATE: f64 = 3.;
/// The fastest the humanoid walks, in metres per second.
pub const RPO_WALKING_SPEED: f64 = 0.5;
/// The fastest the humanoid turns about the vertical, in radians per second.
pub const RPO_TURN_RATE: f64 = 1.;

/// How fast a robot's controller lets it move. The cones are only as true as these.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    /// The fastest the base moves across the floor, in metres per second. Zero for a fixed arm.
    pub base_speed: f64,
    /// The fastest the base turns about the vertical, in radians per second.
    pub base_turn_rate: f64,
    /// The fastest the controller turns any joint, in radians per second. A joint whose URDF
    /// velocity limit is lower keeps that, and a sliding joint always keeps its own.
    pub joint_turn_rate: f64,
}

impl Limits {
    pub fn of(model: Model) -> Self {
        match model {
            Model::RebotArm => Self {
                base_speed: 0.,
                base_turn_rate: 0.,
                joint_turn_rate: REBOT_ARM_JOINT_RATE,
            },
            Model::Rpo => Self {
                base_speed: RPO_WALKING_SPEED,
                base_turn_rate: RPO_TURN_RATE,
                joint_turn_rate: RPO_JOINT_RATE,
            },
        }
    }

    /// The fastest the controller moves a joint, in radians or metres per second.
    pub fn joint_rate(&self, motion: &Motion) -> f64 {
        match motion.kind {
            MotionKind::Prismatic => motion.velocity_limit,
            MotionKind::Revolute | MotionKind::Continuous => {
                motion.velocity_limit.min(self.joint_turn_rate)
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum ConeError {
    #[error("link `{0}` is not in the model's table of sizes")]
    NoSize(String),
    #[error("link `{0}` has a size that is negative or not finite")]
    BadSize(String),
    #[error("a speed limit is negative or not finite")]
    BadLimits,
    #[error("{got} frames for a robot with {expected} links")]
    FrameCount { expected: usize, got: usize },
    #[error("a link is more than {MAX_COORDINATE} m from the world's origin along an axis")]
    TooFar,
}

/// A robot's links as capsules that only need placing at a pose.
#[derive(Clone, Debug, PartialEq)]
pub struct Cones {
    /// One for each link, in the order of [`Tree::links`].
    links: Vec<LinkCone>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LinkCone {
    /// Where the link's segment ends, in the link's frame. It starts at the origin.
    pub far_end: Vector3,
    /// The capsule's radius where the joint data has no age.
    radius: f64,
    pub table_radius: f32,
    /// The fastest any point of the link's meshes moves, in any pose within the joints' limits.
    speed: f64,
}

impl Cones {
    /// Bounds horizontal mesh reach in every joint pose by the fully stretched 3D chain.
    pub fn reach(&self, tree: &Tree) -> f64 {
        self.links
            .iter()
            .enumerate()
            .map(|(index, link)| {
                let chain = std::iter::successors(tree.links()[index].joint.as_ref(), |joint| {
                    tree.links()[joint.parent].joint.as_ref()
                })
                .map(stretch)
                .sum::<f64>();
                chain + link.far_end.length() + link.radius
            })
            .fold(0., f64::max)
    }

    pub fn links(&self) -> &[LinkCone] {
        &self.links
    }

    pub fn new(tree: &Tree, sizes: &Sizes, limits: &Limits) -> Result<Self, ConeError> {
        let Limits {
            base_speed,
            base_turn_rate,
            joint_turn_rate,
        } = *limits;
        if ![base_speed, base_turn_rate, joint_turn_rate]
            .iter()
            .all(|limit| limit.is_finite() && *limit >= 0.)
        {
            return Err(ConeError::BadLimits);
        }
        let links = tree
            .links()
            .iter()
            .enumerate()
            .map(|(index, link)| {
                let size = sizes
                    .links
                    .iter()
                    .find(|size| size.link == link.name)
                    .ok_or_else(|| ConeError::NoSize(link.name.clone()))?;
                let lengths = [size.radius, size.extent];
                if !(lengths
                    .iter()
                    .all(|length| length.is_finite() && *length >= 0.)
                    && size.tip.iter().flatten().all(|value| value.is_finite()))
                {
                    return Err(ConeError::BadSize(link.name.clone()));
                }
                let far_end = far_end(tree, index, size.tip);
                Ok(LinkCone {
                    far_end,
                    table_radius: size.radius,
                    radius: f64::from(size.radius) + ROUNDING_ALLOWANCE,
                    speed: top_speed(tree, index, far_end, size, limits),
                })
            })
            .collect::<Result<_, _>>()?;
        Ok(Self { links })
    }

    /// One capsule for each link, in the order of [`Tree::links`], holding the link now.
    ///
    /// `frames` are the links' frames as [`Tree::link_frames`] returns them, from joint positions
    /// read `data_age` ago.
    pub fn capsules(
        &self,
        frames: &[Isometry3],
        data_age: Duration,
    ) -> Result<Vec<Capsule>, ConeError> {
        self.capsule_iter(frames, data_age)?.collect()
    }

    pub fn capsule_iter<'a>(
        &'a self,
        frames: &'a [Isometry3],
        data_age: Duration,
    ) -> Result<impl Iterator<Item = Result<Capsule, ConeError>> + 'a, ConeError> {
        if frames.len() != self.links.len() {
            return Err(ConeError::FrameCount {
                expected: self.links.len(),
                got: frames.len(),
            });
        }
        let data_age = data_age.as_secs_f64();
        Ok(frames.iter().zip(&self.links).map(move |(frame, link)| {
            let ends = [frame.translation, frame * link.far_end];
            // False for a coordinate that is not a number.
            if !ends
                .iter()
                .all(|end| end.abs().max_element() <= MAX_COORDINATE)
            {
                return Err(ConeError::TooFar);
            }
            Ok(Capsule {
                a: single(ends[0]),
                b: single(ends[1]),
                radius: f32_at_least(link.radius + link.speed * data_age),
                speed: f32_at_least(link.speed),
            })
        }))
    }
}

/// Where a link's segment ends, in the link's frame: at `tip` where the model's sizes give one,
/// otherwise at the middle of the link's child joints, or at the origin where it has none.
///
/// `link` is the link's place in [`Tree::links`].
pub fn far_end(tree: &Tree, link: usize, tip: Option<[f32; 3]>) -> Vector3 {
    if let Some(tip) = tip {
        return double(tip);
    }
    let origins = || {
        tree.child_joints(link)
            .map(|joint| joint.origin.translation)
    };
    match origins().count() {
        0 => Vector3::ZERO,
        count => origins().sum::<Vector3>() / count as f64,
    }
}

/// An upper bound, over every pose within the joints' limits, on how fast any point of a link's
/// meshes moves: the base's speed, plus each joint between the link and the base at its fastest.
fn top_speed(tree: &Tree, link: usize, far_end: Vector3, size: &LinkSize, limits: &Limits) -> f64 {
    let links = tree.links();
    let (radius, extent) = (f64::from(size.radius), f64::from(size.extent));
    // The claim is about the robot, not its capsule, so this is how far the link's meshes reach
    // from its origin: they are within `radius` of the segment and within `extent` of the origin.
    let reach = (far_end.length() + radius).min(extent);
    let joints_to_base = std::iter::successors(links[link].joint.as_ref(), |joint| {
        links[joint.parent].joint.as_ref()
    });
    // `chain` is the farthest the link's origin is from the origin of the joint being added.
    let (speed, chain) = joints_to_base.enumerate().fold(
        (limits.base_speed, 0.),
        |(speed, chain), (above, joint)| {
            let added = joint
                .motion
                .as_ref()
                .map_or(0., |motion| match motion.kind {
                    MotionKind::Prismatic => limits.joint_rate(motion),
                    // A turning joint moves a point by its rate times the point's distance from
                    // its axis.
                    MotionKind::Revolute | MotionKind::Continuous => {
                        let from_axis = match above == 0 {
                            // The link's own joint's axis passes through the link's origin.
                            true => (far_end.cross(motion.axis).length() + radius).min(extent),
                            // A joint further up is no farther from the point than the chain
                            // between them, fully stretched.
                            false => chain + reach,
                        };
                        limits.joint_rate(motion) * from_axis
                    }
                });
            (speed + added, chain + stretch(joint))
        },
    );
    speed + limits.base_turn_rate * (chain + reach)
}

/// The farthest a joint holds its child link's origin from its parent link's origin.
fn stretch(joint: &Joint) -> f64 {
    let travel = joint
        .motion
        .as_ref()
        .map_or(0., |motion| match motion.kind {
            MotionKind::Prismatic => {
                let (lower, upper) = motion.limits_as_f32();
                f64::from(lower.abs().max(upper.abs()))
            }
            MotionKind::Revolute | MotionKind::Continuous => 0.,
        });
    joint.origin.translation.length() + travel
}

fn single(point: Vector3) -> [f32; 3] {
    point.to_array().map(|value| value as f32)
}

fn double(point: [f32; 3]) -> Vector3 {
    Vector3::from_array(point.map(f64::from))
}

/// One upright capsule holding all of `capsules`, moving as fast as the fastest of them. `None`
/// where there are none.
///
/// Its segment is the vertical through the first capsule's `a`.
pub fn enclosing(capsules: &[Capsule]) -> Option<Capsule> {
    let [x, y, _] = capsules.first()?.a;
    let ends = || capsules.iter().flat_map(|capsule| [capsule.a, capsule.b]);
    let heights = || ends().map(|end| end[2]);
    let a = [x, y, heights().fold(f32::INFINITY, f32::min)];
    let b = [x, y, heights().fold(f32::NEG_INFINITY, f32::max)];
    let segment = [double(a), double(b)];
    // A point's distance from a segment is convex along a line, so each capsule is farthest
    // from this one at an end of its own segment.
    let radius = capsules
        .iter()
        .flat_map(|capsule| {
            [capsule.a, capsule.b]
                .map(|end| segment_distance(&segment, double(end)) + f64::from(capsule.radius))
        })
        .fold(0., f64::max);
    Some(Capsule {
        a,
        b,
        radius: f32_at_least(radius),
        speed: capsules
            .iter()
            .map(|capsule| capsule.speed)
            .fold(0., f32::max),
    })
}

/// The closest two sets of capsules come to each other.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gap {
    /// The distance between the nearest pair's surfaces, in metres, rounded down. Negative where
    /// they overlap, and negative infinity where a cone has no bound. Never NaN.
    pub distance: f32,
    /// The place in the first set of the capsule of the nearest pair.
    pub a: usize,
    /// The place in the second set of the other.
    pub b: usize,
}

/// The smallest gap between any capsule of `a` and any capsule of `b`, with each of `b` grown to
/// the cone it is `age_b_seconds` after it was sent. `None` where either set is empty.
pub fn gap(a: &[Capsule], b: &[Capsule], age_b_seconds: f32) -> Option<Gap> {
    a.iter()
        .enumerate()
        .flat_map(|(at_a, a)| {
            b.iter()
                .enumerate()
                .map(move |(at_b, b)| (at_a, a, at_b, b))
        })
        .map(|(at_a, a, at_b, b)| {
            let (_, _, between) =
                segments_nearest(&[double(a.a), double(a.b)], &[double(b.a), double(b.b)]);
            let distance = between - f64::from(a.radius) - f64::from(b.radius_after(age_b_seconds));
            Gap {
                // Capsules that give no distance count as overlapping.
                distance: match distance.is_nan() {
                    true => f32::NEG_INFINITY,
                    false => f32_at_most(distance),
                },
                a: at_a,
                b: at_b,
            }
        })
        .min_by(|left, right| left.distance.total_cmp(&right.distance))
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;

    use super::*;
    use crate::kinematics::base_frame;
    use crate::wire::Pose;

    /// A shoulder and an elbow turning about Z at up to 2 and 4 rad/s, with an upper arm 1 m and
    /// a forearm 0.5 m long along X, and a hand fixed to the forearm.
    const PLANAR_ARM: &str = r#"
        <robot name="planar">
          <link name="base"/>
          <link name="upper_arm"/>
          <link name="forearm"/>
          <link name="hand"/>
          <joint name="shoulder" type="revolute">
            <parent link="base"/> <child link="upper_arm"/>
            <axis xyz="0 0 1"/>
            <limit lower="-3" upper="3" velocity="2"/>
          </joint>
          <joint name="elbow" type="revolute">
            <origin xyz="1 0 0"/>
            <parent link="upper_arm"/> <child link="forearm"/>
            <axis xyz="0 0 1"/>
            <limit lower="-2" upper="2" velocity="4"/>
          </joint>
          <joint name="wrist" type="fixed">
            <origin xyz="0.5 0 0"/>
            <parent link="forearm"/> <child link="hand"/>
          </joint>
        </robot>"#;

    /// Sizes whose sums and products with the arm's lengths and rates are exact in binary, with
    /// meshes that reach as far from each link's origin as its capsule does.
    const PLANAR_SIZES: Sizes = Sizes {
        base_height: 0.,
        links: &[
            LinkSize::new("base", 0.125, 0.125, None),
            LinkSize::new("upper_arm", 0.125, 1.125, None),
            LinkSize::new("forearm", 0.0625, 0.5625, None),
            LinkSize::new("hand", 0.0625, 0.3125, Some([0.25, 0., 0.])),
        ],
    };

    /// A fixed base, and a joint rate above those of the tests' URDFs.
    const STILL_BASE: Limits = Limits {
        base_speed: 0.,
        base_turn_rate: 0.,
        joint_turn_rate: 8.,
    };

    /// [`ROUNDING_ALLOWANCE`], which is a power of two.
    const ALLOWANCE: f32 = ROUNDING_ALLOWANCE as f32;

    fn capsules(urdf: &str, sizes: &Sizes, limits: &Limits, data_age: Duration) -> Vec<Capsule> {
        let tree = Tree::from_urdf(urdf).expect("the test's URDF is well formed");
        let frames = tree
            .link_frames(&vec![0.; tree.joint_count()], Isometry3::IDENTITY)
            .expect("one position per joint");
        Cones::new(&tree, sizes, limits)
            .expect("the test's sizes name every link")
            .capsules(&frames, data_age)
            .expect("one frame per link, near the origin")
    }

    fn speeds(capsules: &[Capsule]) -> Vec<f32> {
        capsules.iter().map(|capsule| capsule.speed).collect()
    }

    fn radii(capsules: &[Capsule]) -> Vec<f32> {
        capsules.iter().map(|capsule| capsule.radius).collect()
    }

    #[test]
    fn segments_run_from_each_joint_to_the_next_or_to_the_tip() {
        let capsules = capsules(PLANAR_ARM, &PLANAR_SIZES, &STILL_BASE, Duration::ZERO);
        let segments = capsules
            .iter()
            .map(|capsule| (capsule.a, capsule.b))
            .collect::<Vec<_>>();
        assert_eq!(
            segments,
            [
                ([0., 0., 0.], [0., 0., 0.]),
                ([0., 0., 0.], [1., 0., 0.]),
                ([1., 0., 0.], [1.5, 0., 0.]),
                ([1.5, 0., 0.], [1.75, 0., 0.]),
            ]
        );
    }

    #[test]
    fn segment_of_a_branching_link_ends_at_the_middle_of_its_child_joints() {
        const FORK: &str = r#"
            <robot name="fork">
              <link name="palm"/> <link name="left"/> <link name="right"/>
              <joint name="left" type="fixed">
                <origin xyz="1 0.5 0"/>
                <parent link="palm"/> <child link="left"/>
              </joint>
              <joint name="right" type="fixed">
                <origin xyz="1 -0.25 0.5"/>
                <parent link="palm"/> <child link="right"/>
              </joint>
            </robot>"#;
        const SIZES: Sizes = Sizes {
            base_height: 0.,
            links: &[
                LinkSize::new("palm", 0.125, 2., None),
                LinkSize::new("left", 0.125, 2., None),
                LinkSize::new("right", 0.125, 2., None),
            ],
        };
        let capsules = capsules(FORK, &SIZES, &STILL_BASE, Duration::ZERO);
        assert_eq!((capsules[0].a, capsules[0].b), ([0.; 3], [1., 0.125, 0.25]));
    }

    #[test]
    fn speed_sums_each_joint_rate_times_the_farthest_reach_from_it() {
        let capsules = capsules(PLANAR_ARM, &PLANAR_SIZES, &STILL_BASE, Duration::ZERO);
        // upper arm: shoulder 2 × (1 + 0.125)
        // forearm: elbow 4 × (0.5 + 0.0625), shoulder 2 × (1 + 0.5 + 0.0625)
        // hand: elbow 4 × (0.5 + 0.25 + 0.0625), shoulder 2 × (1 + 0.5 + 0.25 + 0.0625)
        assert_eq!(speeds(&capsules), [0., 2.25, 2.25 + 3.125, 3.25 + 3.625]);
    }

    #[test]
    fn speed_reaches_no_farther_than_the_meshes() {
        const SHORT_MESHES: Sizes = Sizes {
            base_height: 0.,
            links: &[
                LinkSize::new("base", 0.125, 0.125, None),
                LinkSize::new("upper_arm", 0.125, 0.5, None),
                LinkSize::new("forearm", 0.0625, 0.25, None),
                LinkSize::new("hand", 0.0625, 0.125, Some([0.25, 0., 0.])),
            ],
        };
        let capsules = capsules(PLANAR_ARM, &SHORT_MESHES, &STILL_BASE, Duration::ZERO);
        // upper arm: shoulder 2 × 0.5
        // forearm: elbow 4 × 0.25, shoulder 2 × (1 + 0.25)
        // hand: elbow 4 × (0.5 + 0.125), shoulder 2 × (1 + 0.5 + 0.125)
        assert_eq!(speeds(&capsules), [0., 1., 1. + 2.5, 2.5 + 3.25]);
    }

    #[test]
    fn link_along_its_own_axis_moves_by_its_radius_and_carries_a_fixed_link_by_its_reach() {
        // A shaft along X turning about X at 2 rad/s, with an end fixed 1 m along it.
        const SPINDLE: &str = r#"
            <robot name="spindle">
              <link name="base"/> <link name="shaft"/> <link name="end"/>
              <joint name="spin" type="continuous">
                <parent link="base"/> <child link="shaft"/>
                <axis xyz="1 0 0"/>
                <limit velocity="2"/>
              </joint>
              <joint name="cap" type="fixed">
                <origin xyz="1 0 0"/>
                <parent link="shaft"/> <child link="end"/>
              </joint>
            </robot>"#;
        const SIZES: Sizes = Sizes {
            base_height: 0.,
            links: &[
                LinkSize::new("base", 0.125, 2., None),
                LinkSize::new("shaft", 0.125, 2., None),
                LinkSize::new("end", 0.0625, 2., Some([0.5, 0., 0.])),
            ],
        };
        let capsules = capsules(SPINDLE, &SIZES, &STILL_BASE, Duration::ZERO);
        // shaft: 2 × 0.125
        // end: 2 × (1 + 0.5 + 0.0625)
        assert_eq!(speeds(&capsules), [0., 0.25, 3.125]);
    }

    #[test]
    fn radius_adds_the_allowance_and_the_distance_moved_since_the_joints_were_read() {
        let fresh = capsules(PLANAR_ARM, &PLANAR_SIZES, &STILL_BASE, Duration::ZERO);
        assert_eq!(
            radii(&fresh),
            [
                0.125 + ALLOWANCE,
                0.125 + ALLOWANCE,
                0.0625 + ALLOWANCE,
                0.0625 + ALLOWANCE
            ]
        );
        let aged = capsules(
            PLANAR_ARM,
            &PLANAR_SIZES,
            &STILL_BASE,
            Duration::from_millis(500),
        );
        assert_eq!(
            radii(&aged),
            [
                0.125 + ALLOWANCE,
                0.125 + 1.125 + ALLOWANCE,
                0.0625 + 2.6875 + ALLOWANCE,
                0.0625 + 3.4375 + ALLOWANCE
            ]
        );
    }

    #[test]
    fn radius_and_speed_round_up() {
        let walking = Limits {
            base_speed: 0.7,
            ..STILL_BASE
        };
        let capsules = capsules(PLANAR_ARM, &PLANAR_SIZES, &walking, Duration::from_nanos(1));
        // The nearest `f32` to 0.7 is below it.
        assert_eq!(capsules[0].speed, (0.7_f64 as f32).next_up());
        assert!(f64::from(0.7_f64 as f32) < 0.7);
        // The upper arm moves 2.95 nm in 1 ns, under half the step between `f32`s at 0.125.
        assert_eq!(capsules[1].radius, (0.125 + ALLOWANCE).next_up());
    }

    #[test]
    fn controller_limits_cap_joints_and_add_the_base() {
        let limits = Limits {
            base_speed: 0.5,
            base_turn_rate: 1.,
            joint_turn_rate: 1.,
        };
        let capsules = capsules(PLANAR_ARM, &PLANAR_SIZES, &limits, Duration::ZERO);
        // Walking, then the base's turn and each joint at 1 rad/s times the reach from it.
        assert_eq!(
            speeds(&capsules),
            [
                0.5 + 0.125,
                0.5 + 1.125 + 1.125,
                0.5 + 1.5625 + 1.5625 + 0.5625,
                0.5 + 1.8125 + 1.8125 + 0.8125,
            ]
        );
    }

    #[test]
    fn sliding_joint_adds_its_speed_and_its_travel_to_the_reach() {
        // A wrist turning about Z at 1 rad/s carries a finger that slides up to 0.25 m along Y
        // at 0.125 m/s, and reaches 0.5 m along X.
        const GRIPPER: &str = r#"
            <robot name="gripper">
              <link name="base"/> <link name="palm"/> <link name="finger"/>
              <joint name="wrist" type="continuous">
                <parent link="base"/> <child link="palm"/>
                <axis xyz="0 0 1"/>
                <limit velocity="1"/>
              </joint>
              <joint name="slide" type="prismatic">
                <parent link="palm"/> <child link="finger"/>
                <axis xyz="0 1 0"/>
                <limit lower="-0.25" upper="0.125" velocity="0.125"/>
              </joint>
            </robot>"#;
        const SIZES: Sizes = Sizes {
            base_height: 0.,
            links: &[
                LinkSize::new("base", 0.125, 2., None),
                LinkSize::new("palm", 0.125, 2., None),
                LinkSize::new("finger", 0.125, 2., Some([0.5, 0., 0.])),
            ],
        };
        let capsules = capsules(GRIPPER, &SIZES, &STILL_BASE, Duration::ZERO);
        assert_eq!(speeds(&capsules), [0., 0.125, 0.125 + (0.25 + 0.5 + 0.125)]);
    }

    #[test]
    fn capsules_follow_the_base() {
        let tree = Tree::from_urdf(PLANAR_ARM).expect("the test's URDF is well formed");
        let pose = Pose {
            x: 2.,
            y: -1.,
            yaw: 0.,
        };
        let frames = tree
            .link_frames(&[0., 0.], base_frame(pose, 0.5))
            .expect("one position per joint");
        let capsules = Cones::new(&tree, &PLANAR_SIZES, &STILL_BASE)
            .expect("the sizes name every link")
            .capsules(&frames, Duration::ZERO)
            .expect("one frame per link, near the origin");
        assert_eq!(
            (capsules[3].a, capsules[3].b),
            ([3.5, -1., 0.5], [3.75, -1., 0.5])
        );
    }

    #[test]
    fn missing_size_and_bad_sizes_and_limits_are_refused() {
        let tree = Tree::from_urdf(PLANAR_ARM).expect("the test's URDF is well formed");
        let short = Sizes {
            base_height: 0.,
            links: &PLANAR_SIZES.links[..3],
        };
        assert_eq!(
            Cones::new(&tree, &short, &STILL_BASE),
            Err(ConeError::NoSize("hand".to_owned()))
        );
        for hand in [
            LinkSize::new("hand", -0.0625, 0.3125, None),
            LinkSize::new("hand", f32::NAN, 0.3125, None),
            LinkSize::new("hand", 0.0625, f32::INFINITY, None),
            LinkSize::new("hand", 0.0625, 0.3125, Some([0., f32::NAN, 0.])),
        ] {
            let mut links = PLANAR_SIZES.links.to_vec();
            links[3] = hand;
            let sizes = Sizes {
                base_height: 0.,
                links: links.leak(),
            };
            assert_eq!(
                Cones::new(&tree, &sizes, &STILL_BASE),
                Err(ConeError::BadSize("hand".to_owned())),
                "{hand:?}"
            );
        }
        for limits in [
            Limits {
                base_speed: -1.,
                ..STILL_BASE
            },
            Limits {
                base_turn_rate: f64::INFINITY,
                ..STILL_BASE
            },
            Limits {
                joint_turn_rate: f64::NAN,
                ..STILL_BASE
            },
            Limits {
                joint_turn_rate: f64::INFINITY,
                ..STILL_BASE
            },
            Limits {
                joint_turn_rate: -1.,
                ..STILL_BASE
            },
        ] {
            assert_eq!(
                Cones::new(&tree, &PLANAR_SIZES, &limits),
                Err(ConeError::BadLimits),
                "{limits:?}"
            );
        }
    }

    #[test]
    fn frames_of_the_wrong_number_or_too_far_away_are_refused() {
        let tree = Tree::from_urdf(PLANAR_ARM).expect("the test's URDF is well formed");
        let cones = Cones::new(&tree, &PLANAR_SIZES, &STILL_BASE).expect("every link has a size");
        let frames_at = |x: f32| {
            let pose = Pose { x, y: 0., yaw: 0. };
            tree.link_frames(&[0., 0.], base_frame(pose, 0.))
                .expect("one position per joint")
        };
        assert_eq!(
            cones.capsules(&frames_at(0.)[..3], Duration::ZERO),
            Err(ConeError::FrameCount {
                expected: 4,
                got: 3
            })
        );
        // The hand's segment ends 1.75 m along X from the base.
        let hand_ends_at = |x: f32| {
            cones
                .capsules(&frames_at(x), Duration::ZERO)
                .map(|capsules| capsules[3].b)
        };
        assert_eq!(hand_ends_at(14.25), Ok([16., 0., 0.]));
        assert_eq!(hand_ends_at(14.25_f32.next_up()), Err(ConeError::TooFar));
        assert_eq!(hand_ends_at(-20.), Err(ConeError::TooFar));
    }

    /// A pseudo-random sequence that is the same on every run.
    struct Sequence(u64);

    impl Sequence {
        /// The next value, from `low` up to `high`.
        fn between(&mut self, low: f64, high: f64) -> f64 {
            const MULTIPLIER: u64 = 6_364_136_223_846_793_005;
            const INCREMENT: u64 = 1_442_695_040_888_963_407;
            /// 2⁵³: the high 53 bits of the state become a fraction.
            const STEPS: f64 = 9_007_199_254_740_992.;
            self.0 = self.0.wrapping_mul(MULTIPLIER).wrapping_add(INCREMENT);
            low + (high - low) * ((self.0 >> 11) as f64 / STEPS)
        }

        /// A share of a limit, in either direction: half the time all of it.
        fn share(&mut self) -> f64 {
            let share = self.between(-2., 2.);
            share.clamp(-1., 1.)
        }

        fn direction(&mut self) -> Vector3 {
            let mut axis = || self.between(-1., 1.);
            Vector3::new(axis(), axis(), axis()).normalize_or(Vector3::X)
        }
    }

    /// Moves a robot `MOVES` times from a pseudo-random pose within its limits to one nearby, and
    /// asserts that no point of a link moved farther than its capsule's speed allows in the
    /// shortest time `limits` allow for the move.
    fn assert_no_point_outruns_its_capsule(tree: &Tree, sizes: &Sizes, limits: &Limits) {
        const MOVES: usize = 300;
        /// How long a move at full speed takes, in seconds. Short, so that the straight line a
        /// point's displacement measures is close to the arc it travelled.
        const STEP: f64 = 0.01;
        /// How far from the world's origin the base starts, in metres.
        const FLOOR: f64 = 2.;

        let cones = Cones::new(tree, sizes, limits).expect("the table names every link");
        let joints = tree.moving_joints();
        let rates = joints
            .iter()
            .map(|(_, motion)| match motion.kind {
                MotionKind::Prismatic => motion.velocity_limit,
                MotionKind::Revolute | MotionKind::Continuous => {
                    motion.velocity_limit.min(limits.joint_turn_rate)
                }
            })
            .collect::<Vec<_>>();
        let mut random = Sequence(1);
        for _ in 0..MOVES {
            let (from, to): (Vec<f32>, Vec<f32>) = joints
                .iter()
                .zip(&rates)
                .map(|((_, motion), rate)| {
                    let (lower, upper) = motion.limits_as_f32();
                    let low = f64::from(lower).max(-PI);
                    let high = f64::from(upper).min(PI);
                    let from = random.between(low, high);
                    let to = from + rate * STEP * random.share();
                    (
                        (from as f32).clamp(lower, upper),
                        (to as f32).clamp(lower, upper),
                    )
                })
                .unzip();
            let start = Pose {
                x: random.between(-FLOOR, FLOOR) as f32,
                y: random.between(-FLOOR, FLOOR) as f32,
                yaw: random.between(-PI, PI) as f32,
            };
            let walked = limits.base_speed * STEP * random.share();
            let heading = random.between(-PI, PI);
            let end = Pose {
                x: start.x + (walked * heading.cos()) as f32,
                y: start.y + (walked * heading.sin()) as f32,
                yaw: start.yaw + (limits.base_turn_rate * STEP * random.share()) as f32,
            };

            let difference = |from: f32, to: f32| f64::from(to) - f64::from(from);
            let base_moves = [
                (
                    difference(start.x, end.x).hypot(difference(start.y, end.y)),
                    limits.base_speed,
                ),
                (difference(start.yaw, end.yaw).abs(), limits.base_turn_rate),
            ];
            let joint_moves = from
                .iter()
                .zip(&to)
                .zip(&rates)
                .map(|((from, to), rate)| (difference(*from, *to).abs(), *rate));
            // What cannot move has not: a limit of zero gives a displacement of zero above.
            let seconds = joint_moves
                .chain(base_moves)
                .filter(|(_, rate)| *rate > 0.)
                .map(|(moved, rate)| moved / rate)
                .fold(0., f64::max);
            assert!(seconds > 0., "the move goes nowhere");

            let height = f64::from(sizes.base_height);
            let frames = [(&from, start), (&to, end)].map(|(positions, pose)| {
                tree.link_frames(positions, base_frame(pose, height))
                    .expect("one position per joint, within its limits")
            });
            let capsules = cones
                .capsules(&frames[0], Duration::ZERO)
                .expect("one frame per link, near the origin");
            for (index, link) in tree.links().iter().enumerate() {
                let size = sizes
                    .links
                    .iter()
                    .find(|size| size.link == link.name)
                    .expect("the table names every link");
                let (radius, extent) = (f64::from(size.radius), f64::from(size.extent));
                let far_end = far_end(tree, index, size.tip);
                // On the segment and on the capsule's surface, pulled in to where the meshes end.
                let points = [
                    Vector3::ZERO,
                    0.5 * far_end,
                    far_end,
                    radius * random.direction(),
                    0.5 * far_end + radius * random.direction(),
                    far_end + radius * random.direction(),
                ]
                .map(|point| point.clamp_length_max(extent));
                let allowed = f64::from(capsules[index].speed) * seconds;
                for point in points {
                    let moved = (frames[1][index] * point - frames[0][index] * point).length();
                    assert!(
                        moved <= allowed,
                        "{point} of {} moved {moved} m where its speed allows {allowed} m",
                        link.name
                    );
                }
            }
        }
    }

    #[test]
    fn no_point_of_a_link_outruns_its_capsule_speed() {
        // A column turning on a walking base, a boom pitching on a tilted joint at its top, a
        // slider along the boom and a hook fixed below the slider.
        const CRANE: &str = r#"
            <robot name="crane">
              <link name="base"/> <link name="column"/> <link name="boom"/>
              <link name="slider"/> <link name="hook"/>
              <joint name="swing" type="continuous">
                <parent link="base"/> <child link="column"/>
                <axis xyz="0 0 1"/>
                <limit velocity="1"/>
              </joint>
              <joint name="luff" type="revolute">
                <origin xyz="0 0.1 1" rpy="0.5 0 0.25"/>
                <parent link="column"/> <child link="boom"/>
                <axis xyz="0 1 0"/>
                <limit lower="-1" upper="0.5" velocity="2"/>
              </joint>
              <joint name="trolley" type="prismatic">
                <origin xyz="1 0 0"/>
                <parent link="boom"/> <child link="slider"/>
                <axis xyz="1 0 0"/>
                <limit lower="-0.5" upper="0.3" velocity="0.2"/>
              </joint>
              <joint name="hang" type="fixed">
                <origin xyz="0 0 -0.2" rpy="0 0.3 0"/>
                <parent link="slider"/> <child link="hook"/>
              </joint>
            </robot>"#;
        const SIZES: Sizes = Sizes {
            base_height: 0.25,
            links: &[
                LinkSize::new("base", 0.3, 0.4, None),
                LinkSize::new("column", 0.1, 1.05, None),
                LinkSize::new("boom", 0.08, 1.4, None),
                LinkSize::new("slider", 0.05, 0.12, None),
                LinkSize::new("hook", 0.04, 0.3, Some([0.1, 0., -0.25])),
            ],
        };
        let limits = Limits {
            base_speed: 0.5,
            base_turn_rate: 1.,
            joint_turn_rate: 1.5,
        };
        let tree = Tree::from_urdf(CRANE).expect("the test's URDF is well formed");
        assert_no_point_outruns_its_capsule(&tree, &SIZES, &limits);
    }

    fn capsule(a: [f32; 3], b: [f32; 3], radius: f32, speed: f32) -> Capsule {
        Capsule {
            a,
            b,
            radius,
            speed,
        }
    }

    #[test]
    fn gap_measures_between_segments_and_points() {
        let along_x = capsule([-1., 0., 0.], [1., 0., 0.], 0., 0.);
        let skew = capsule([0., -1., 2.], [0., 1., 2.], 0., 0.);
        let point = capsule([4., 4., 0.], [4., 4., 0.], 0., 0.);
        let distance = |a, b| gap(&[a], &[b], 0.).map(|gap| gap.distance);
        assert_eq!(distance(along_x, skew), Some(2.));
        assert_eq!(distance(point, along_x), Some(5.));
    }

    #[test]
    fn gap_subtracts_both_radii_and_grows_the_second_set_by_age() {
        let a = [capsule([0., 0., 0.], [1., 0., 0.], 0.25, 8.)];
        let b = [
            capsule([0., 4., 0.], [1., 4., 0.], 0.5, 0.),
            capsule([0., 6., 0.], [1., 6., 0.], 0.25, 2.),
        ];
        let fresh = Gap {
            distance: 3.25,
            a: 0,
            b: 0,
        };
        assert_eq!(gap(&a, &b, 0.), Some(fresh));
        // After 2 s the farther capsule has grown by 4 m and is the nearer.
        let aged = Gap {
            distance: 6. - 0.25 - 4.25,
            a: 0,
            b: 1,
        };
        assert_eq!(gap(&a, &b, 2.), Some(aged));
        let overlapping = Gap {
            distance: -2.5,
            a: 0,
            b: 1,
        };
        assert_eq!(gap(&a, &b, 4.), Some(overlapping));
    }

    #[test]
    fn gap_at_an_infinite_age_is_unbounded_for_what_moves_and_at_an_unknown_age_for_all() {
        let a = [capsule([0., 0., 0.], [1., 0., 0.], 0.25, 8.)];
        let still = capsule([0., 4., 0.], [1., 4., 0.], 0.5, 0.);
        let moving = capsule([0., 6., 0.], [1., 6., 0.], 0.25, 2.);
        let unbounded = Gap {
            distance: f32::NEG_INFINITY,
            a: 0,
            b: 1,
        };
        assert_eq!(gap(&a, &[still, moving], f32::INFINITY), Some(unbounded));
        let unknown = Gap {
            distance: f32::NEG_INFINITY,
            a: 0,
            b: 0,
        };
        assert_eq!(gap(&a, &[still, moving], f32::NAN), Some(unknown));
        let unchanged = Gap {
            distance: 3.25,
            a: 0,
            b: 0,
        };
        assert_eq!(gap(&a, &[still], f32::INFINITY), Some(unchanged));
    }

    #[test]
    fn gap_rounds_down() {
        let a = [capsule([0., 0., 0.], [1., 0., 0.], 0.1, 0.)];
        let b = [capsule([0., 1., 0.], [1., 1., 0.], 0.1, 0.)];
        // 1 less twice the `f32` nearest to 0.1 is just under 0.8, whose nearest `f32` is above
        // it.
        let distance = gap(&a, &b, 0.).map(|gap| gap.distance);
        assert_eq!(distance, Some(0.8_f32.next_down()));
        assert!(1. - 2. * f64::from(0.1_f32) < f64::from(0.8_f32));
    }

    #[test]
    fn gap_names_the_nearest_pair() {
        let a = [
            capsule([0., 0., 0.], [0., 0., 1.], 0.5, 0.),
            capsule([5., 0., 0.], [5., 0., 1.], 0.5, 0.),
        ];
        let b = [
            capsule([0., 9., 0.], [0., 9., 1.], 0.5, 0.),
            capsule([5., 3., 0.], [5., 3., 1.], 0.5, 0.),
        ];
        let nearest = Gap {
            distance: 2.,
            a: 1,
            b: 1,
        };
        assert_eq!(gap(&a, &b, 0.), Some(nearest));
        assert_eq!(gap(&a, &[], 0.), None);
        assert_eq!(gap(&[], &b, 0.), None);
    }

    #[test]
    fn enclosing_capsule_holds_every_capsule() {
        // A body 1 m tall with a radius of 0.25 m, and an arm held 0.75 m out to the side at
        // a height of 1.5 m.
        let body = capsule([2., 3., 0.], [2., 3., 1.], 0.25, 1.);
        let arm = capsule([2., 3., 1.5], [2.75, 3., 1.5], 0.125, 3.);
        assert_eq!(
            enclosing(&[body, arm]),
            Some(capsule([2., 3., 0.], [2., 3., 1.5], 0.75 + 0.125, 3.))
        );
        assert_eq!(enclosing(&[]), None);
    }

    #[test]
    fn enclosing_capsule_rounds_its_radius_up() {
        // The arm's end is 0.3 m out and its radius 0.1 m more. The nearest `f32` to their sum
        // is below it.
        let arm = capsule([0., 0., 0.], [0.3, 0., 0.], 0.1, 0.);
        let radius = f64::from(0.3_f32) + f64::from(0.1_f32);
        assert!(f64::from(radius as f32) < radius);
        assert_eq!(
            enclosing(&[arm]).map(|capsule| capsule.radius),
            Some((radius as f32).next_up())
        );
    }

    #[test]
    #[ignore = "reads the robot models, which scripts/fetch-models downloads"]
    fn no_point_of_a_real_model_outruns_its_capsule_speed() {
        for (model, urdf) in [
            (Model::RebotArm, "models/rebot_arm/urdf/ReBot_Arm_DM.urdf"),
            (Model::Rpo, "models/rpo/urdf/rpo.urdf"),
        ] {
            let urdf = std::fs::read_to_string(urdf).expect("scripts/fetch-models has been run");
            let tree = Tree::from_urdf(&urdf).expect("the model's URDF is well formed");
            assert_no_point_outruns_its_capsule(&tree, Sizes::of(model), &Limits::of(model));
        }
    }
}
