//! A robot's joints read from its URDF, and controller joint limits.
//!
//! Lengths are in metres and angles in radians, as in a URDF.

use golf::spaces::Isometry3;
use golf::spaces::Rotation3;
use golf::spaces::Vector3;

/// A robot's links and the joints between them.
#[derive(Clone, Debug, PartialEq)]
pub struct Tree {
    /// The root first, and every other link after its parent. A link's children are in the order
    /// the URDF lists their joints.
    links: Vec<Link>,
    joint_count: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub name: String,
    /// What attaches it to its parent. `None` for the root.
    pub joint: Option<Joint>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Joint {
    pub name: String,
    /// The parent link's place in [`Tree::links`], always before the child's own.
    pub parent: usize,
    /// The child link's frame in the parent's, with the joint at position zero.
    pub origin: Isometry3,
    /// `None` for a fixed joint.
    pub motion: Option<Motion>,
}

/// How a joint moves its child link.
#[derive(Clone, Debug, PartialEq)]
pub struct Motion {
    pub kind: MotionKind,
    /// Unit length, in the child link's frame.
    pub axis: Vector3,
    /// The lowest position, in radians or metres. Negative infinity for a continuous joint.
    pub lower: f64,
    /// The highest position. Infinity for a continuous joint.
    pub upper: f64,
    /// The fastest the joint moves, in radians or metres per second.
    pub velocity_limit: f64,
    /// The joint's place in the robot's joint order: its position is `positions[index]`.
    pub index: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotionKind {
    /// Turns about the axis, between limits.
    Revolute,
    /// Turns about the axis, without limits.
    Continuous,
    /// Slides along the axis.
    Prismatic,
}

#[derive(Debug, thiserror::Error)]
pub enum KinematicsError {
    #[error("the URDF is not XML")]
    Xml(#[from] roxmltree::Error),
    #[error("the root element is `{0}`, not `robot`")]
    NotARobot(String),
    #[error("a `{0}` element has no name")]
    Unnamed(&'static str),
    #[error("joint `{joint}` has no {what}")]
    Missing { joint: String, what: &'static str },
    #[error("joint `{joint}`'s {what} is not {count} finite numbers")]
    BadNumbers {
        joint: String,
        what: &'static str,
        count: usize,
    },
    #[error("joint `{joint}` has a negative velocity limit")]
    NegativeVelocity { joint: String },
    #[error("joint `{joint}`'s lower limit is above its upper limit")]
    LimitsReversed { joint: String },
    #[error("joint `{joint}` is of type `{kind}`, which is not supported")]
    UnsupportedJoint { joint: String, kind: String },
    #[error("joint `{joint}` moves about an axis of zero length")]
    ZeroAxis { joint: String },
    #[error("joint `{joint}` names link `{link}`, which the URDF does not have")]
    UnknownLink { joint: String, link: String },
    #[error("link `{0}` is in the URDF twice")]
    DuplicateLink(String),
    #[error("joint `{0}` is in the URDF twice")]
    DuplicateJoint(String),
    #[error("link `{0}` is the child of more than one joint")]
    SeveralParents(String),
    #[error("{0} links have no parent, where a robot has one")]
    Roots(usize),
    #[error("some links are joined in a loop")]
    Loop,
    #[error("{got} joint positions for a robot with {expected} joints")]
    JointCount { expected: usize, got: usize },
    #[error("a joint position or the base's frame is not finite")]
    NotFinite,
    #[error("joint index {joint} is at {position}, outside its limits")]
    OutOfLimits { joint: usize, position: f32 },
}

impl Tree {
    /// Reads the links and joints of a URDF.
    ///
    /// The robot's joint order is the order the URDF lists its joints, leaving out fixed ones.
    /// A `mimic` is ignored: a joint that has one still has its own position.
    pub fn from_urdf(urdf: &str) -> Result<Self, KinematicsError> {
        let document = roxmltree::Document::parse(urdf)?;
        let robot = document.root_element();
        if robot.tag_name().name() != "robot" {
            return Err(KinematicsError::NotARobot(
                robot.tag_name().name().to_owned(),
            ));
        }
        let elements = |name: &'static str| {
            robot
                .children()
                .filter(move |node| node.is_element() && node.tag_name().name() == name)
        };

        let names = elements("link")
            .map(|link| {
                link.attribute("name")
                    .ok_or(KinematicsError::Unnamed("link"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        if let Some(twice) = repeated(names.iter().copied()) {
            return Err(KinematicsError::DuplicateLink(twice.to_owned()));
        }

        let mut joints = elements("joint")
            .map(|joint| UrdfJoint::read(joint, &names))
            .collect::<Result<Vec<_>, _>>()?;
        if let Some(twice) = repeated(joints.iter().map(|joint| joint.name)) {
            return Err(KinematicsError::DuplicateJoint(twice.to_owned()));
        }
        let moving = joints
            .iter_mut()
            .filter_map(|joint| joint.motion.as_mut())
            .enumerate();
        let joint_count = moving.map(|(index, motion)| motion.index = index).count();
        let joint_into = |link: usize| joints.iter().filter(move |joint| joint.child == link);
        if let Some(link) = (0..names.len()).find(|&link| joint_into(link).count() > 1) {
            return Err(KinematicsError::SeveralParents(names[link].to_owned()));
        }
        let roots = (0..names.len())
            .filter(|&link| joint_into(link).next().is_none())
            .collect::<Vec<_>>();
        let [root] = roots[..] else {
            return Err(KinematicsError::Roots(roots.len()));
        };

        // Depth first, so that each limb's links are together. `waiting` holds links whose parent
        // is placed, with the parent's place.
        let mut links = Vec::with_capacity(names.len());
        let mut waiting = vec![(root, None)];
        while let Some((link, attached)) = waiting.pop() {
            let place = links.len();
            links.push(Link {
                name: names[link].to_owned(),
                joint: attached.map(|(joint, parent): (&UrdfJoint, usize)| Joint {
                    name: joint.name.to_owned(),
                    parent,
                    origin: joint.origin,
                    motion: joint.motion.clone(),
                }),
            });
            waiting.extend(
                joints
                    .iter()
                    .rev()
                    .filter(|joint| joint.parent == link)
                    .map(|joint| (joint.child, Some((joint, place)))),
            );
        }
        if links.len() != names.len() {
            return Err(KinematicsError::Loop);
        }
        Ok(Self { links, joint_count })
    }

    pub fn links(&self) -> &[Link] {
        &self.links
    }

    /// The joints that attach a child to the link at `link` in [`Tree::links`].
    pub fn child_joints(&self, link: usize) -> impl Iterator<Item = &Joint> {
        self.links
            .iter()
            .filter_map(|child| child.joint.as_ref())
            .filter(move |joint| joint.parent == link)
    }

    /// Number of positions in a wire joint state, including dependent joints.
    pub fn joint_count(&self) -> usize {
        self.joint_count
    }

    /// The joints that move, each with how it moves, in the robot's joint order.
    pub fn moving_joints(&self) -> Vec<(&Joint, &Motion)> {
        let mut joints = self
            .links
            .iter()
            .filter_map(|link| {
                let joint = link.joint.as_ref()?;
                Some((joint, joint.motion.as_ref()?))
            })
            .collect::<Vec<_>>();
        joints.sort_by_key(|(_, motion)| motion.index);
        joints
    }

    /// Forward kinematics in metres, in link order. Used to verify scripted contact points.
    /// This does not replace golf's collision geometry or clearance checks.
    pub fn placements(
        &self,
        base: Isometry3,
        positions: &[f32],
    ) -> Result<Vec<Isometry3>, KinematicsError> {
        self.check_positions(positions)?;
        if !base.translation.is_finite() || !base.rotation.is_finite() {
            return Err(KinematicsError::NotFinite);
        }
        let mut placed = Vec::with_capacity(self.links.len());
        for link in &self.links {
            let at = match &link.joint {
                None => base,
                Some(joint) => {
                    let relative = match &joint.motion {
                        None => Isometry3::IDENTITY,
                        Some(motion) => {
                            let value = f64::from(positions[motion.index]);
                            match motion.kind {
                                MotionKind::Prismatic => {
                                    Isometry3::from_parts(motion.axis * value, Rotation3::IDENTITY)
                                }
                                _ => Isometry3::from_parts(
                                    Vector3::ZERO,
                                    Rotation3::from_axis_angle(motion.axis, value),
                                ),
                            }
                        }
                    };
                    placed[joint.parent] * joint.origin * relative
                }
            };
            placed.push(at);
        }
        Ok(placed)
    }

    /// Refuses `positions` unless there is one finite position for each moving joint, within
    /// [`Motion::limits_as_f32`].
    pub fn check_positions(&self, positions: &[f32]) -> Result<(), KinematicsError> {
        if positions.len() != self.joint_count {
            return Err(KinematicsError::JointCount {
                expected: self.joint_count,
                got: positions.len(),
            });
        }
        if !positions.iter().all(|position| position.is_finite()) {
            return Err(KinematicsError::NotFinite);
        }
        self.links
            .iter()
            .filter_map(|link| {
                let joint = link.joint.as_ref()?;
                Some((joint, joint.motion.as_ref()?))
            })
            .try_for_each(|(_, motion)| {
                let position = positions[motion.index];
                let (lower, upper) = motion.limits_as_f32();
                match (lower..=upper).contains(&position) {
                    true => Ok(()),
                    false => Err(KinematicsError::OutOfLimits {
                        joint: motion.index,
                        position,
                    }),
                }
            })
    }
}

impl Motion {
    /// The lowest and highest positions as `f32`, each rounded away from the other.
    ///
    /// Positions travel as `f32`, and the `f32` nearest to a limit can be just beyond it. This
    /// range holds that value and nothing further out.
    pub fn limits_as_f32(&self) -> (f32, f32) {
        (f32_at_most(self.lower), f32_at_least(self.upper))
    }
}

/// The largest `f32` that is not above `value`.
pub(crate) fn f32_at_most(value: f64) -> f32 {
    let nearest = value as f32;
    match f64::from(nearest) > value {
        true => nearest.next_down(),
        false => nearest,
    }
}

/// The smallest `f32` that is not below `value`.
pub(crate) fn f32_at_least(value: f64) -> f32 {
    let nearest = value as f32;
    match f64::from(nearest) < value {
        true => nearest.next_up(),
        false => nearest,
    }
}

/// The first of `names` that an earlier one equals.
fn repeated<'a>(names: impl Iterator<Item = &'a str> + Clone) -> Option<&'a str> {
    names.clone().enumerate().find_map(|(at, name)| {
        names
            .clone()
            .take(at)
            .any(|earlier| earlier == name)
            .then_some(name)
    })
}

/// A `<joint>` as the URDF has it, with its links as places in the URDF's list of links.
struct UrdfJoint<'a> {
    name: &'a str,
    parent: usize,
    child: usize,
    origin: Isometry3,
    motion: Option<Motion>,
}

impl<'a> UrdfJoint<'a> {
    /// Reads one `<joint>`, leaving [`Motion::index`] at zero.
    fn read(node: roxmltree::Node<'a, '_>, links: &[&str]) -> Result<Self, KinematicsError> {
        let name = node
            .attribute("name")
            .ok_or(KinematicsError::Unnamed("joint"))?;
        let missing = |what| KinematicsError::Missing {
            joint: name.to_owned(),
            what,
        };
        let child = |tag: &str| {
            node.children()
                .find(|child| child.is_element() && child.tag_name().name() == tag)
        };
        let text = |tag: &str, attribute: &str| {
            child(tag).and_then(|element| element.attribute(attribute))
        };
        let link = |tag: &str, what| {
            let link = text(tag, "link").ok_or_else(|| missing(what))?;
            links
                .iter()
                .position(|known| *known == link)
                .ok_or_else(|| KinematicsError::UnknownLink {
                    joint: name.to_owned(),
                    link: link.to_owned(),
                })
        };

        let [x, y, z] = numbers(text("origin", "xyz"), name, "origin xyz")?.unwrap_or_default();
        let [roll, pitch, yaw] =
            numbers(text("origin", "rpy"), name, "origin rpy")?.unwrap_or_default();
        let origin = Isometry3::from_parts(
            Vector3::new(x, y, z),
            Rotation3::from_rotation_z(yaw)
                * Rotation3::from_rotation_y(pitch)
                * Rotation3::from_rotation_x(roll),
        );

        let kind = match node.attribute("type").ok_or_else(|| missing("type"))? {
            "revolute" => Some(MotionKind::Revolute),
            "continuous" => Some(MotionKind::Continuous),
            "prismatic" => Some(MotionKind::Prismatic),
            "fixed" => None,
            other => {
                return Err(KinematicsError::UnsupportedJoint {
                    joint: name.to_owned(),
                    kind: other.to_owned(),
                });
            }
        };
        let motion = kind
            .map(|kind| {
                let axis = numbers(text("axis", "xyz"), name, "axis")?
                    .map_or(Vector3::X, Vector3::from_array);
                let axis = axis.try_normalize().ok_or(KinematicsError::ZeroAxis {
                    joint: name.to_owned(),
                })?;
                let [velocity_limit] = numbers(text("limit", "velocity"), name, "velocity limit")?
                    .ok_or_else(|| missing("velocity limit"))?;
                if velocity_limit < 0. {
                    return Err(KinematicsError::NegativeVelocity {
                        joint: name.to_owned(),
                    });
                }
                let (lower, upper) = match kind {
                    MotionKind::Continuous => (f64::NEG_INFINITY, f64::INFINITY),
                    MotionKind::Revolute | MotionKind::Prismatic => {
                        let [lower] = numbers(text("limit", "lower"), name, "lower limit")?
                            .unwrap_or_default();
                        let [upper] = numbers(text("limit", "upper"), name, "upper limit")?
                            .unwrap_or_default();
                        (lower, upper)
                    }
                };
                if lower > upper {
                    return Err(KinematicsError::LimitsReversed {
                        joint: name.to_owned(),
                    });
                }
                Ok(Motion {
                    kind,
                    axis,
                    lower,
                    upper,
                    velocity_limit,
                    index: 0,
                })
            })
            .transpose()?;

        Ok(Self {
            name,
            parent: link("parent", "parent link")?,
            child: link("child", "child link")?,
            origin,
            motion,
        })
    }
}

/// The `N` numbers of an attribute such as `xyz="0 0 1"`, or `None` where the URDF leaves the
/// attribute out.
fn numbers<const N: usize>(
    text: Option<&str>,
    joint: &str,
    what: &'static str,
) -> Result<Option<[f64; N]>, KinematicsError> {
    let Some(text) = text else {
        return Ok(None);
    };
    let values = text
        .split_whitespace()
        .map(|value| value.parse().ok().filter(|value: &f64| value.is_finite()))
        .collect::<Option<Vec<_>>>();
    values
        .and_then(|values| values.try_into().ok())
        .map(Some)
        .ok_or_else(|| KinematicsError::BadNumbers {
            joint: joint.to_owned(),
            what,
            count: N,
        })
}

#[cfg(test)]
mod tests {

    use super::*;

    /// A shoulder and an elbow turning about Z, with an upper arm 1 m and a forearm 0.5 m long
    /// along X.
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

    fn tree(urdf: &str) -> Tree {
        Tree::from_urdf(urdf).expect("the test's URDF is well formed")
    }

    /// Two fingers sliding apart on a palm, and a thumb turning on it. The URDF lists the thumb's
    /// tip before the thumb, and a joint whose axis is not unit length.
    const HAND: &str = r#"
        <robot name="hand">
          <link name="tip"/>
          <link name="palm"/>
          <link name="left"/>
          <link name="thumb"/>
          <link name="right"/>
          <joint name="tip" type="continuous">
            <origin xyz="0 0 0.1"/>
            <parent link="thumb"/> <child link="tip"/>
            <limit velocity="1"/>
          </joint>
          <joint name="left" type="prismatic">
            <parent link="palm"/> <child link="left"/>
            <axis xyz="0 2 0"/>
            <limit lower="0" upper="0.05" velocity="0.1"/>
          </joint>
          <joint name="thumb" type="revolute">
            <parent link="palm"/> <child link="thumb"/>
            <axis xyz="0 1 0"/>
            <limit lower="-2" upper="2" velocity="3"/>
          </joint>
          <joint name="right" type="prismatic">
            <parent link="palm"/> <child link="right"/>
            <axis xyz="0 -1 0"/>
            <limit lower="0" upper="0.05" velocity="0.1"/>
          </joint>
        </robot>"#;

    #[test]
    fn links_are_parent_first_and_joints_in_document_order() {
        let tree = tree(HAND);
        let links = tree.links().iter().map(|link| link.name.as_str());
        assert_eq!(
            links.collect::<Vec<_>>(),
            ["palm", "left", "thumb", "tip", "right"]
        );
        let joints = tree.moving_joints();
        let joints = joints.iter().map(|(joint, _)| joint.name.as_str());
        assert_eq!(
            joints.collect::<Vec<_>>(),
            ["tip", "left", "thumb", "right"]
        );
    }

    #[test]
    fn limits_are_read_and_a_continuous_joint_has_none() {
        let tree = tree(HAND);
        let limits = tree
            .moving_joints()
            .iter()
            .map(|(_, motion)| (motion.lower, motion.upper, motion.velocity_limit))
            .collect::<Vec<_>>();
        assert_eq!(
            limits,
            [
                (f64::NEG_INFINITY, f64::INFINITY, 1.),
                (0., 0.05, 0.1),
                (-2., 2., 3.),
                (0., 0.05, 0.1),
            ]
        );
    }

    #[test]
    fn wrong_number_of_positions_is_refused() {
        let tree = tree(PLANAR_ARM);
        assert!(matches!(
            tree.check_positions(&[0.; 3]),
            Err(KinematicsError::JointCount {
                expected: 2,
                got: 3
            })
        ));
        assert!(matches!(
            tree.check_positions(&[0.]),
            Err(KinematicsError::JointCount {
                expected: 2,
                got: 1
            })
        ));
    }

    #[test]
    fn position_is_refused_from_the_first_f32_beyond_a_limit() {
        // Neither limit is an `f32`: the nearest to the upper one is above it, and the nearest
        // to the lower one is below it.
        const UPPER: f32 = 0.05;
        const LOWER: f32 = -0.3;
        let tree = tree(
            r#"<robot name="slider">
                 <link name="base"/> <link name="finger"/>
                 <joint name="slide" type="prismatic">
                   <parent link="base"/> <child link="finger"/>
                   <limit lower="-0.3" upper="0.05" velocity="1"/>
                 </joint>
               </robot>"#,
        );
        assert!(f64::from(UPPER) > 0.05 && f64::from(LOWER) < -0.3);
        for within in [UPPER, UPPER.next_down(), LOWER, LOWER.next_up()] {
            assert!(tree.check_positions(&[within]).is_ok());
        }
        for beyond in [UPPER.next_up(), LOWER.next_down()] {
            assert!(
                matches!(
                    tree.check_positions(&[beyond]),
                    Err(KinematicsError::OutOfLimits { joint, position })
                        if joint == 0 && position == beyond
                ),
                "{beyond}"
            );
        }
    }

    #[test]
    fn limit_that_is_an_f32_is_not_widened() {
        let tree = tree(
            r#"<robot name="slider">
                 <link name="base"/> <link name="finger"/>
                 <joint name="slide" type="prismatic">
                   <parent link="base"/> <child link="finger"/>
                   <limit lower="-0.25" upper="0.5" velocity="1"/>
                 </joint>
               </robot>"#,
        );
        let (_, motion) = tree.moving_joints()[0];
        assert_eq!(motion.limits_as_f32(), (-0.25, 0.5));
    }

    #[test]
    fn continuous_joint_takes_any_finite_position() {
        // Positions in joint order: tip, left, thumb, right.
        let frames = tree(HAND).check_positions(&[f32::MAX, 0., 0., 0.]);
        assert!(frames.is_ok(), "{frames:?}");
    }

    /// A robot of links `a` and `b`, and `c` where a joint names it, with `joints` between them.
    fn robot(joints: &str) -> Result<Tree, KinematicsError> {
        Tree::from_urdf(&format!(
            r#"<robot name="r"><link name="a"/><link name="b"/><link name="c"/>{joints}</robot>"#
        ))
    }

    const C_TO_A: &str =
        r#"<joint name="ca" type="fixed"><parent link="c"/><child link="a"/></joint>"#;
    const C_TO_B: &str =
        r#"<joint name="cb" type="fixed"><parent link="c"/><child link="b"/></joint>"#;
    const A_TO_B: &str =
        r#"<joint name="ab" type="fixed"><parent link="a"/><child link="b"/></joint>"#;
    const B_TO_C: &str =
        r#"<joint name="bc" type="fixed"><parent link="b"/><child link="c"/></joint>"#;

    #[test]
    fn malformed_urdfs_are_reported() {
        use KinematicsError as E;
        assert!(matches!(Tree::from_urdf("<robot>"), Err(E::Xml(_))));
        assert!(matches!(
            Tree::from_urdf("<sdf/>"),
            Err(E::NotARobot(root)) if root == "sdf"
        ));
        assert!(matches!(
            Tree::from_urdf("<robot><link/></robot>"),
            Err(E::Unnamed("link"))
        ));
        assert!(matches!(
            Tree::from_urdf(r#"<robot><link name="a"/><link name="a"/></robot>"#),
            Err(E::DuplicateLink(link)) if link == "a"
        ));
        assert!(matches!(
            robot(r#"<joint type="fixed"/>"#),
            Err(E::Unnamed("joint"))
        ));
        assert!(matches!(
            robot(&format!("{A_TO_B}{}", B_TO_C.replace("bc", "ab"))),
            Err(E::DuplicateJoint(joint)) if joint == "ab"
        ));
        assert!(matches!(
            robot(r#"<joint name="j"><parent link="a"/><child link="b"/></joint>"#),
            Err(E::Missing { what: "type", .. })
        ));
        assert!(matches!(
            robot(r#"<joint name="j" type="fixed"><child link="b"/></joint>"#),
            Err(E::Missing {
                what: "parent link",
                ..
            })
        ));
        assert!(matches!(
            robot(r#"<joint name="j" type="fixed"><parent link="a"/><child link="z"/></joint>"#),
            Err(E::UnknownLink { link, .. }) if link == "z"
        ));
        assert!(matches!(
            robot(r#"<joint name="j" type="hinge"><parent link="a"/><child link="b"/></joint>"#),
            Err(E::UnsupportedJoint { kind, .. }) if kind == "hinge"
        ));
        assert!(matches!(
            robot(
                r#"<joint name="j" type="fixed"><origin xyz="0 0"/>
                   <parent link="a"/><child link="b"/></joint>"#
            ),
            Err(E::BadNumbers {
                what: "origin xyz",
                count: 3,
                ..
            })
        ));
        assert!(matches!(
            robot(
                r#"<joint name="j" type="fixed"><origin rpy="0 nan 0"/>
                   <parent link="a"/><child link="b"/></joint>"#
            ),
            Err(E::BadNumbers {
                what: "origin rpy",
                count: 3,
                ..
            })
        ));
        assert!(matches!(
            robot(
                r#"<joint name="j" type="revolute"><axis xyz="0 0 0"/>
                   <parent link="a"/><child link="b"/><limit velocity="1"/></joint>"#
            ),
            Err(E::ZeroAxis { .. })
        ));
        assert!(matches!(
            robot(
                r#"<joint name="j" type="revolute">
                   <parent link="a"/><child link="b"/><limit lower="0" upper="1"/></joint>"#
            ),
            Err(E::Missing {
                what: "velocity limit",
                ..
            })
        ));
        assert!(matches!(
            robot(
                r#"<joint name="j" type="prismatic">
                   <parent link="a"/><child link="b"/><limit velocity="-1"/></joint>"#
            ),
            Err(E::NegativeVelocity { .. })
        ));
        assert!(matches!(
            robot(
                r#"<joint name="j" type="revolute"><parent link="a"/><child link="b"/>
                   <limit lower="1" upper="-1" velocity="1"/></joint>"#
            ),
            Err(E::LimitsReversed { joint }) if joint == "j"
        ));
    }

    #[test]
    fn links_that_do_not_form_one_tree_are_reported() {
        use KinematicsError as E;
        assert!(matches!(robot(A_TO_B), Err(E::Roots(2))));
        assert!(matches!(
            robot(&format!(
                "{A_TO_B}{C_TO_B}"
            )),
            Err(E::SeveralParents(link)) if link == "b"
        ));
        assert!(matches!(robot(&format!("{B_TO_C}{C_TO_B}")), Err(E::Loop)));
        assert!(matches!(
            robot(&format!("{A_TO_B}{B_TO_C}{C_TO_A}")),
            Err(E::Roots(0))
        ));
    }

    #[test]
    fn fixed_joint_ignores_its_axis() {
        let tree = robot(&format!(
            r#"{B_TO_C}<joint name="ab" type="fixed"><axis xyz="0 0 0"/>
               <parent link="a"/><child link="b"/></joint>"#
        ))
        .expect("a fixed joint needs no axis");
        assert_eq!(tree.joint_count(), 0);
    }
}
