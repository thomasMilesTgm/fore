//! Robot geometry boundary. Kinematics, clearance and containment live behind this module.

use std::time::Duration;

use crate::cone::ConeError;
use crate::cone::Cones;
use crate::cone::Limits;
use crate::cone::Sizes;
pub use crate::cone::gap;
use crate::kinematics;
use crate::kinematics::KinematicsError;
use crate::kinematics::Tree;
use crate::wire;
use crate::wire::Message;
use crate::wire::Model;
use crate::wire::Pose;
use crate::wire::State;
#[cfg(feature = "bridge")]
#[path = "bridge/check.rs"]
pub mod check;

#[derive(Debug, thiserror::Error)]
pub enum TwinError {
    #[error("the message is not a state")]
    NotAState,
    #[error("model exceeds the bounded capsule capacity")]
    TooManyLinks,
    #[error("model id does not match the loaded URDF, geometry and limits")]
    ModelMismatch,
    #[error("the joint state is for a {got:?}, and this robot is a {expected:?}")]
    WrongModel { expected: Model, got: Model },
    #[error(transparent)]
    Kinematics(#[from] KinematicsError),
    #[error(transparent)]
    Cone(#[from] ConeError),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    pub(crate) model: Model,
    pub(crate) model_id: wire::ModelId,
    pub(crate) tree: Tree,
    pub(crate) cones: Cones,
    pub(crate) base_height: f32,
}

impl Shape {
    pub fn new(
        model: Model,
        urdf: &str,
        sizes: &Sizes,
        limits: &Limits,
    ) -> Result<Self, TwinError> {
        let tree = Tree::from_urdf(urdf)?;
        if tree.links().len() > MAX_BOUND_CAPSULES {
            return Err(TwinError::TooManyLinks);
        }
        Ok(Self {
            model,
            model_id: model_id(urdf, sizes, limits),
            cones: Cones::new(&tree, sizes, limits)?,
            tree,
            base_height: sizes.base_height,
        })
    }

    pub fn from_urdf(model: Model, urdf: &str) -> Result<Self, TwinError> {
        Self::new(model, urdf, Sizes::of(model), &Limits::of(model))
    }

    pub fn model(&self) -> Model {
        self.model
    }

    pub fn id(&self) -> wire::ModelId {
        self.model_id
    }

    pub fn reach(&self) -> f64 {
        self.cones.reach(&self.tree)
    }

    pub fn tree(&self) -> &Tree {
        &self.tree
    }

    /// One capsule per link, holding the robot with its base at `pose` and its joints at
    /// `joints`. Joints outside their limits are refused.
    pub fn capsules(&self, pose: Pose, joints: &[f32]) -> Result<Vec<Capsule>, TwinError> {
        self.positioned(pose, joints)?.capsules()
    }

    pub fn positioned(&self, pose: Pose, joints: &[f32]) -> Result<Positioned<'_>, TwinError> {
        let base = kinematics::base_frame(pose, f64::from(self.base_height));
        Ok(Positioned {
            shape: self,
            frames: self.tree.link_frames(joints, base)?,
        })
    }

    /// Validates model identity and joint limits. The plan is not checked.
    pub fn checked<'a>(&self, joint_state: &'a Message) -> Result<&'a State, TwinError> {
        let wire::Body::State(state) = &joint_state.body else {
            return Err(TwinError::NotAState);
        };
        if state.model != self.model {
            return Err(TwinError::WrongModel {
                expected: self.model,
                got: state.model,
            });
        }
        if state.model_id != self.model_id {
            return Err(TwinError::ModelMismatch);
        }
        self.tree.check_positions(&state.joints)?;
        Ok(state)
    }

    pub fn published(
        &self,
        joint_state: &Message,
        cell: u8,
        seq: u32,
    ) -> Result<Message, TwinError> {
        let state = self.checked(joint_state)?;
        // Refuse poses outside the coordinate range covered by the rounding allowance.
        self.capsules(state.pose, &state.joints)?;
        Ok(Message {
            robot: joint_state.robot,
            seq,
            sent_ns: joint_state.sent_ns,
            body: wire::Body::State(State {
                cell,
                ..state.clone()
            }),
        })
    }
}

pub const MAX_BOUND_CAPSULES: usize = 64;
pub type Capsules = arrayvec::ArrayVec<Capsule, MAX_BOUND_CAPSULES>;

pub struct Workspace {
    frames: Vec<golf::spaces::Isometry3>,
}

impl Default for Workspace {
    fn default() -> Self {
        Self {
            frames: Vec::with_capacity(MAX_BOUND_CAPSULES),
        }
    }
}

impl Workspace {
    pub fn capsules(
        &mut self,
        shape: &Shape,
        pose: Pose,
        joints: &[f32],
    ) -> Result<Capsules, TwinError> {
        let base = kinematics::base_frame(pose, f64::from(shape.base_height));
        shape
            .tree
            .link_frames_into(joints, base, &mut self.frames)?;
        Ok(shape
            .cones
            .capsule_iter(&self.frames, Duration::ZERO)?
            .collect::<Result<Capsules, _>>()?)
    }

    pub fn prepare(
        &mut self,
        models: &Models,
        state: &State,
    ) -> Result<Option<Capsules>, TwinError> {
        let Some(shape) = models.get(&state.model_id) else {
            return Ok(None);
        };
        if shape.model != state.model {
            return Err(TwinError::WrongModel {
                expected: shape.model,
                got: state.model,
            });
        }
        self.capsules(shape, state.pose, &state.joints).map(Some)
    }
}

pub struct Positioned<'a> {
    shape: &'a Shape,
    frames: Vec<golf::spaces::Isometry3>,
}

impl Positioned<'_> {
    pub fn capsules(&self) -> Result<Vec<Capsule>, TwinError> {
        Ok(self.shape.cones.capsules(&self.frames, Duration::ZERO)?)
    }

    #[cfg(feature = "bridge")]
    pub fn claim<'a>(
        &'a self,
        held: &'a [Capsule],
        elapsed_ns: u64,
        belief_age: f32,
    ) -> impl Iterator<Item = ((check::Margin, check::Margin), check::Margin)> + 'a {
        check::cap_margins(self.shape.cones.links(), &self.frames, held, elapsed_ns).zip(
            check::margins(self.shape.cones.links(), &self.frames, held, belief_age),
        )
    }
}

/// SHA-256 of the versioned model encoding specified in docs/design.md.
pub fn model_id(urdf: &str, sizes: &Sizes, limits: &Limits) -> wire::ModelId {
    use sha2::Digest;
    let mut hash = sha2::Sha256::new();
    hash.update(b"fore-model-v1\0");
    hash.update((urdf.len() as u64).to_le_bytes());
    hash.update(urdf.as_bytes());
    hash.update(sizes.base_height.to_le_bytes());
    hash.update((sizes.links.len() as u64).to_le_bytes());
    sizes.links.iter().for_each(|link| {
        hash.update((link.link.len() as u64).to_le_bytes());
        hash.update(link.link.as_bytes());
        hash.update(link.radius.to_le_bytes());
        hash.update(link.extent.to_le_bytes());
        hash.update([u8::from(link.tip.is_some())]);
        if let Some(tip) = link.tip {
            tip.iter()
                .for_each(|value| hash.update(value.to_le_bytes()));
        }
    });
    [
        limits.base_speed,
        limits.base_turn_rate,
        limits.joint_turn_rate,
    ]
    .iter()
    .for_each(|value| hash.update(value.to_le_bytes()));
    hash.finalize().into()
}

#[derive(Clone, Debug)]
pub struct Models(std::collections::BTreeMap<wire::ModelId, Shape>);

impl Models {
    pub fn new(shapes: impl IntoIterator<Item = Shape>) -> Self {
        Self(
            shapes
                .into_iter()
                .map(|shape| (shape.id(), shape))
                .collect(),
        )
    }

    pub fn get(&self, id: &wire::ModelId) -> Option<&Shape> {
        self.0.get(id)
    }
}

#[cfg(target_os = "qnx")]
pub const ARM_URDF_PATH: &str = "/data/ReBot_Arm_DM.urdf";
#[cfg(target_os = "qnx")]
pub const HUMANOID_URDF_PATH: &str = "/data/rpo.urdf";
#[cfg(not(target_os = "qnx"))]
pub const ARM_URDF_PATH: &str = "models/rebot_arm/urdf/ReBot_Arm_DM.urdf";
#[cfg(not(target_os = "qnx"))]
pub const HUMANOID_URDF_PATH: &str = "models/rpo/urdf/rpo.urdf";

/// A rounded cylinder around part of a robot: every point within `radius` of the segment from
/// `a` to `b`, in the world frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Capsule {
    pub a: [f32; 3],
    pub b: [f32; 3],
    pub radius: f32,
    /// The fastest this part can move, in metres per second.
    pub speed: f32,
}

impl Capsule {
    /// Grown radius rounded up: negative age is zero, NaN gives infinity, and zero speed
    /// preserves the radius at every non-NaN age.
    pub fn radius_after(&self, age_seconds: f32) -> f32 {
        if age_seconds.is_nan() {
            return f32::INFINITY;
        }
        if self.speed == 0. {
            return self.radius;
        }
        let grown = f64::from(self.radius) + f64::from(self.speed) * f64::from(age_seconds.max(0.));
        let nearest = grown as f32;
        match f64::from(nearest) < grown {
            true => nearest.next_up(),
            false => nearest,
        }
    }
}

#[cfg(test)]
mod capsule_tests {
    use super::*;
    #[test]
    fn a_capsule_grows_with_age() {
        let capsule = Capsule {
            a: [0.; 3],
            b: [1., 0., 0.],
            radius: 0.25,
            speed: 2.,
        };
        assert_eq!(capsule.radius_after(0.), 0.25);
        assert_eq!(capsule.radius_after(0.5), 1.25);
        assert_eq!(capsule.radius_after(-1.), 0.25);
        assert_eq!(capsule.radius_after(f32::NEG_INFINITY), 0.25);
        assert_eq!(capsule.radius_after(f32::INFINITY), f32::INFINITY);
        assert_eq!(capsule.radius_after(f32::NAN), f32::INFINITY);
        // The growth is under half the step between `f32`s at 0.25.
        assert_eq!(capsule.radius_after(1e-9), 0.25_f32.next_up());
    }

    #[test]
    fn a_capsule_with_no_speed_keeps_its_radius_at_an_infinite_age() {
        let capsule = Capsule {
            a: [0.; 3],
            b: [1., 0., 0.],
            radius: 0.25,
            speed: 0.,
        };
        assert_eq!(capsule.radius_after(f32::INFINITY), 0.25);
    }
}

#[cfg(test)]
mod model_tests {
    use super::*;
    use crate::cone::LinkSize;

    const URDF: &str = "<robot name=\"one\"><link name=\"base\"/></robot>";
    const SIZES: Sizes = Sizes {
        base_height: 0.,
        links: &[LinkSize::new("base", 0.125, 0.25, Some([0., 0., 0.125]))],
    };
    const LIMITS: Limits = Limits {
        base_speed: 0.,
        base_turn_rate: 0.,
        joint_turn_rate: 1.,
    };

    #[test]
    fn identity_covers_exact_urdf_geometry_and_speed_limits() {
        let id = model_id(URDF, &SIZES, &LIMITS);
        const EXPECTED: wire::ModelId = [
            0x05, 0x8c, 0x11, 0x3e, 0x18, 0x7f, 0x42, 0xaa, 0xcf, 0x3d, 0x93, 0x33, 0xec, 0x45,
            0xe4, 0x60, 0xfc, 0x98, 0x3d, 0x9d, 0x53, 0xb1, 0x34, 0x63, 0x27, 0x43, 0x7a, 0x4f,
            0x01, 0x66, 0x00, 0xa3,
        ];
        assert_eq!(id, EXPECTED);
        assert_ne!(id, model_id(&format!("{URDF}\n"), &SIZES, &LIMITS));
        assert_ne!(
            id,
            model_id(
                URDF,
                &Sizes {
                    base_height: 1.,
                    ..SIZES
                },
                &LIMITS
            )
        );
        for link in [
            LinkSize {
                link: "other",
                ..SIZES.links[0]
            },
            LinkSize {
                radius: 0.25,
                ..SIZES.links[0]
            },
            LinkSize {
                extent: 0.5,
                ..SIZES.links[0]
            },
            LinkSize {
                tip: None,
                ..SIZES.links[0]
            },
            LinkSize {
                tip: Some([0., 1., 0.125]),
                ..SIZES.links[0]
            },
        ] {
            let sizes = Sizes {
                links: Box::leak(Box::new([link])),
                ..SIZES
            };
            assert_ne!(id, model_id(URDF, &sizes, &LIMITS));
        }
        for limits in [
            Limits {
                base_speed: 1.,
                ..LIMITS
            },
            Limits {
                base_turn_rate: 1.,
                ..LIMITS
            },
            Limits {
                joint_turn_rate: 2.,
                ..LIMITS
            },
        ] {
            assert_ne!(id, model_id(URDF, &SIZES, &limits));
        }
    }
}
