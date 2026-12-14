//! Controller limits, model identity tables and conservative cell discovery reach.

use golf::spaces::Vector3;

use crate::joints::Joint;
use crate::joints::Motion;
use crate::joints::MotionKind;
use crate::joints::Tree;
use crate::wire::Model;

// Preserves the discovery regions used by existing deployments, in metres.
const DISCOVERY_PADDING: f64 = 1. / 1_048_576.;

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
            Model::Golfer => &GOLFER,
            Model::Target => &TARGET,
            Model::GolfBall => &GOLF_BALL,
        }
    }
}

/// Fixed mounting height used only by the jobs layout, in metres.
#[cfg(test)]
pub const JOBS_PLATFORM_HEIGHT: f32 = 1.1;
#[cfg(test)]
pub const JOBS_ARM: Sizes = Sizes {
    base_height: JOBS_PLATFORM_HEIGHT,
    ..REBOT_ARM
};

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
            Model::GolfBall => Self {
                base_speed: crate::ballistic::SPEED_CAP,
                base_turn_rate: 0.,
                joint_turn_rate: 0.,
            },
            Model::Rpo | Model::Golfer | Model::Target => Self {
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
pub enum ModelError {
    #[error("link `{0}` is not in the model's table of sizes")]
    NoSize(String),
    #[error("link `{0}` has a size that is negative or not finite")]
    BadSize(String),
    #[error("a speed limit is negative or not finite")]
    BadLimits,
}

/// Pose-independent reach used for cell discovery.
#[derive(Clone, Debug, PartialEq)]
pub struct DiscoveryReach {
    /// One for each link, in the order of [`Tree::links`].
    links: Vec<LinkReach>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LinkReach {
    /// Where the link's segment ends, in the link's frame. It starts at the origin.
    pub far_end: Vector3,
    /// The capsule's radius where the joint data has no age.
    radius: f64,
}

impl DiscoveryReach {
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

    pub fn new(tree: &Tree, sizes: &Sizes, limits: &Limits) -> Result<Self, ModelError> {
        let Limits {
            base_speed,
            base_turn_rate,
            joint_turn_rate,
        } = *limits;
        if ![base_speed, base_turn_rate, joint_turn_rate]
            .iter()
            .all(|limit| limit.is_finite() && *limit >= 0.)
        {
            return Err(ModelError::BadLimits);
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
                    .ok_or_else(|| ModelError::NoSize(link.name.clone()))?;
                let lengths = [size.radius, size.extent];
                if !(lengths
                    .iter()
                    .all(|length| length.is_finite() && *length >= 0.)
                    && size.tip.iter().flatten().all(|value| value.is_finite()))
                {
                    return Err(ModelError::BadSize(link.name.clone()));
                }
                let far_end = far_end(tree, index, size.tip);
                Ok(LinkReach {
                    far_end,
                    radius: f64::from(size.radius) + DISCOVERY_PADDING,
                })
            })
            .collect::<Result<_, _>>()?;
        Ok(Self { links })
    }
}

/// Where a link's segment ends, in the link's frame: at `tip` where the model's sizes give one,
/// otherwise at the middle of the link's child joints, or at the origin where it has none.
///
/// `link` is the link's place in [`Tree::links`].
fn far_end(tree: &Tree, link: usize, tip: Option<[f32; 3]>) -> Vector3 {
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

fn double(point: [f32; 3]) -> Vector3 {
    Vector3::from_array(point.map(f64::from))
}

pub const GOLF_BALL: Sizes = Sizes {
    base_height: 0.,
    links: &[LinkSize::new("ball", 0.021335, 0.021335, None)],
};

// Club collision solids and the fall pivot are part of the ordinary cap geometry.
const fn golfer_links() -> [LinkSize; RPO.links.len() + 2] {
    let mut out =
        [LinkSize::new("club", 0.10, 0.85, Some([0., 0., -0.763626])); RPO.links.len() + 2];
    let mut i = 0;
    while i < RPO.links.len() {
        out[i] = RPO.links[i];
        i += 1;
    }
    out[RPO.links.len() + 1] = LinkSize::new("tee", 0.005, 0.03, Some([0., 0., 0.028665]));
    out
}
const fn target_links() -> [LinkSize; RPO.links.len() + 2] {
    let mut out = [LinkSize::new("fall_pivot", 0., 0., None); RPO.links.len() + 2];
    let mut i = 0;
    while i < RPO.links.len() {
        out[i] = RPO.links[i];
        i += 1;
    }
    out[RPO.links.len() + 1] = LinkSize::new("fall_riser", 0., 0.754, None);
    out
}
pub const GOLFER: Sizes = Sizes {
    base_height: RPO.base_height,
    links: &golfer_links(),
};
pub const TARGET: Sizes = Sizes {
    base_height: 0.,
    links: &target_links(),
};
