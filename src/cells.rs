use std::collections::BTreeSet;
use std::time::Duration;

use crate::cone::Cones;
use crate::cone::Limits;
use crate::cone::Sizes;
use crate::kinematics::Tree;
use crate::twin::TwinError;
use crate::wire::Model;
use crate::wire::Pose;

// Discovery lead in seconds.
pub const JOIN_LEAD: f64 = 1.;
// Extra departure distance in metres.
pub const HYSTERESIS: f64 = 0.25;
// Sample age and next-decision budget in seconds.
pub const SAMPLE_RESERVE: f64 =
    (MAX_DECISION_AGE.as_millis() + UPDATE_BUDGET.as_millis()) as f64 / 1_000.;
pub const UPDATE_BUDGET: Duration = Duration::from_millis(20);
const MAX_DECISION_AGE: Duration = Duration::from_millis(100);
// Original floor dimensions in metres.
const MIN_REGION_WIDTH: f64 = 1.9;
const MIN_REGION_DEPTH: f64 = 1.5;

// Kinematics only, from Seeed-Projects/reBot-DevArm and Roboparty/roboto_origin.
pub const ARM_URDF: &str = include_str!("cells/arm.urdf");
#[cfg(test)]
const HUMANOID_URDF: &str = include_str!("cells/humanoid.urdf");

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "bridge", derive(serde::Serialize))]
pub struct Cell {
    pub id: u8,
    pub name: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub d: f64,
}

impl Cell {
    pub fn distance(&self, pose: Pose) -> f64 {
        let dx = ((f64::from(pose.x) - self.x).abs() - self.w / 2.).max(0.);
        let dy = ((f64::from(pose.y) - self.y).abs() - self.d / 2.).max(0.);
        dx.hypot(dy)
    }
}

pub fn demo() -> Result<Vec<Cell>, TwinError> {
    let tree = Tree::from_urdf(ARM_URDF)?;
    let cones = Cones::new(
        &tree,
        Sizes::of(Model::RebotArm),
        &Limits::of(Model::RebotArm),
    )?;
    let reach = cones.reach(&tree);
    // Each region encloses both fixed arms' complete reach, and the original floor outline.
    Ok([
        (0, "CELL A", -1.7_f32, -0.9_f32),
        (1, "CELL B", 0.9_f32, 1.7_f32),
    ]
    .into_iter()
    .map(|(id, name, left, right)| Cell {
        id,
        name: name.to_owned(),
        x: (f64::from(left) + f64::from(right)) / 2.,
        y: 0.,
        w: (f64::from(right) - f64::from(left) + 2. * reach).max(MIN_REGION_WIDTH),
        d: (2. * reach).max(MIN_REGION_DEPTH),
    })
    .collect())
}

pub fn cell_at(cells: &[Cell], pose: Pose) -> Option<u8> {
    cells
        .iter()
        .min_by(|a, b| {
            let distance =
                |cell: &Cell| (cell.x - f64::from(pose.x)).hypot(cell.y - f64::from(pose.y));
            distance(a).total_cmp(&distance(b))
        })
        .map(|cell| cell.id)
}

#[derive(Clone, Debug, Default)]
pub struct Membership {
    pub cells: BTreeSet<u8>,
}

impl Membership {
    pub fn update(
        &mut self,
        regions: &[Cell],
        pose: Pose,
        reach: f64,
        speed: f64,
        sample_age: Duration,
    ) {
        if sample_age > MAX_DECISION_AGE {
            return;
        }
        self.cells = regions
            .iter()
            .filter(|cell| {
                let hysteresis = if self.cells.contains(&cell.id) {
                    HYSTERESIS
                } else {
                    0.
                };
                cell.distance(pose) <= reach + speed * (JOIN_LEAD + SAMPLE_RESERVE) + hysteresis
            })
            .map(|cell| cell.id)
            .collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motion::CONTROL_PERIOD;
    use crate::motion::Motion;

    fn region(x: f64, y: f64) -> Cell {
        Cell {
            id: 0,
            name: String::new(),
            x,
            y,
            w: 2.,
            d: 2.,
        }
    }

    #[test]
    fn sampled_capsule_surfaces_fit_reach_and_resident_regions() {
        const SAMPLES: usize = 4096;
        let regions = demo().expect("demo geometry matches");
        for (model, urdf) in [(Model::RebotArm, ARM_URDF), (Model::Rpo, HUMANOID_URDF)] {
            let tree = Tree::from_urdf(urdf).expect("checked-in kinematics parse");
            let cones = Cones::new(&tree, Sizes::of(model), &Limits::of(model))
                .expect("sizes match kinematics");
            let mut seed = 1_u64;
            for sample in 0..SAMPLES {
                let positions = tree
                    .moving_joints()
                    .iter()
                    .map(|(_, motion)| {
                        let (lo, hi) = motion.limits_as_f32();
                        // A deterministic LCG, including both joint-limit endpoints explicitly.
                        const MULTIPLIER: u64 = 6364136223846793005;
                        seed = seed.wrapping_mul(MULTIPLIER).wrapping_add(1);
                        let fraction = match sample {
                            0 => 0.,
                            1 => 1.,
                            _ => (seed >> 32) as f64 / u32::MAX as f64,
                        };
                        (f64::from(lo) + fraction * (f64::from(hi) - f64::from(lo))) as f32
                    })
                    .collect::<Vec<_>>();
                for (index, x) in [-1.7, -0.9, 0.9, 1.7].into_iter().enumerate() {
                    let pose = Pose {
                        x,
                        y: 0.,
                        yaw: sample as f32 / 100.,
                    };
                    let frames = tree
                        .link_frames(
                            &positions,
                            crate::kinematics::base_frame(
                                pose,
                                f64::from(Sizes::of(model).base_height),
                            ),
                        )
                        .expect("sample stays inside joint limits");
                    for (link, frame) in cones.links().iter().zip(frames) {
                        for end in [frame.translation, frame * link.far_end] {
                            let horizontal = (end.x - f64::from(x)).hypot(end.y);
                            let radius = f64::from(link.table_radius);
                            assert!(horizontal + radius <= cones.reach(&tree));
                            if model == Model::RebotArm {
                                let region = &regions[index / 2];
                                assert!((end.x - region.x).abs() + radius <= region.w / 2.);
                                assert!(end.y.abs() + radius <= region.d / 2.);
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn mobile_thresholds_include_the_full_sample_and_update_reserve() {
        let mut member = Membership::default();
        let regions = [region(0., 0.)];
        // 0.88 m reach plus 1 m/s times 1.12 s is exactly 2 m.
        for (x, expected) in [
            (3_f32.next_up(), false),
            (3., true),
            (3.25, true),
            (3.25_f32.next_up(), false),
        ] {
            member.update(
                &regions,
                Pose { x, y: 0., yaw: 0. },
                0.88,
                1.,
                MAX_DECISION_AGE,
            );
            assert_eq!(member.cells.contains(&0), expected);
        }
    }

    #[test]
    fn exact_thresholds_and_reversal_keep_the_closed_boundary() {
        let regions = [region(0., 0.)];
        let mut member = Membership::default();
        // Zero base speed makes both thresholds exactly representable.
        for (x, expected) in [
            (2_f32.next_up(), false),
            (2., true),
            (2.25, true),
            (2.125, true),
            (2.25_f32.next_up(), false),
            (2_f32.next_up(), false),
            (2., true),
        ] {
            member.update(&regions, Pose { x, y: 0., yaw: 0. }, 1., 0., Duration::ZERO);
            assert_eq!(member.cells.contains(&0), expected);
        }
    }

    #[test]
    fn translated_rectangle_edges_and_corners_have_exact_distances() {
        for origin in [0., 1024.] {
            let cell = region(origin, origin);
            for (dx, dy, expected) in [(1., 1., 0.), (4., 5., 5.), (4., 1., 3.)] {
                let pose = Pose {
                    x: (origin + dx) as f32,
                    y: (origin + dy) as f32,
                    yaw: 0.,
                };
                assert_eq!(cell.distance(pose), expected);
            }
        }
    }

    #[test]
    fn processing_latency_cannot_spend_the_next_update_budget() {
        let regions = [region(0., 0.)];
        let far = Pose {
            x: 10.,
            y: 0.,
            yaw: 0.,
        };
        let mut member = Membership { cells: [0].into() };
        // A 100 ms sample takes 19 ms to compute; the next decision is 20 ms later.
        for age_ms in [119, 139] {
            member.update(&regions, far, 1., 0.5, Duration::from_millis(age_ms));
            assert_eq!(member.cells, [0].into());
        }
        member.update(
            &regions,
            far,
            1.,
            0.5,
            MAX_DECISION_AGE + Duration::from_nanos(1),
        );
        assert_eq!(member.cells, [0].into());
        member.update(&regions, far, 1., 0.5, MAX_DECISION_AGE);
        assert!(member.cells.is_empty());
    }

    #[test]
    fn fixed_residents_join_every_region_their_reach_touches() {
        let regions = demo().expect("demo regions");
        let tree = Tree::from_urdf(ARM_URDF).expect("arm kinematics");
        let cones = Cones::new(
            &tree,
            Sizes::of(Model::RebotArm),
            &Limits::of(Model::RebotArm),
        )
        .expect("arm geometry");
        for (x, expected) in [
            (-1.7, vec![0]),
            (-0.9, vec![0, 1]),
            (0.9, vec![0, 1]),
            (1.7, vec![1]),
        ] {
            let mut member = Membership::default();
            member.update(
                &regions,
                Pose { x, y: 0., yaw: 0. },
                cones.reach(&tree),
                0.,
                Duration::ZERO,
            );
            assert_eq!(member.cells.into_iter().collect::<Vec<_>>(), expected);
        }
    }

    #[test]
    fn real_walk_covers_both_computed_regions_at_every_control_step() {
        let regions = demo().expect("arm geometry gives regions");
        let tree = Tree::from_urdf(HUMANOID_URDF).expect("humanoid kinematics parse");
        let limits = Limits::of(Model::Rpo);
        let cones = Cones::new(&tree, Sizes::of(Model::Rpo), &limits).expect("sizes match");
        let reach = cones.reach(&tree);
        for (x, yaw) in [(-2.5, 0.), (2.5, 0.)] {
            let mut walk = Motion::new(Model::Rpo, &tree, Pose { x, y: -0.8, yaw }, "walk", 0, 1.)
                .expect("the real walk is supported");
            let mut membership = Membership::default();
            let mut joins = [0; 2];
            let mut leaves = [0; 2];
            let mut overlap = false;
            // One 10 s traverse; membership updates at 50 Hz, assertions at 100 Hz.
            for step in 0..=if x < 0. { 1001 } else { 1317 } {
                if step % 2 == 0 {
                    let previous = membership.cells.clone();
                    membership.update(
                        &regions,
                        walk.pose(),
                        reach,
                        limits.base_speed,
                        Duration::ZERO,
                    );
                    for cell in membership.cells.difference(&previous) {
                        joins[*cell as usize] += 1;
                    }
                    for cell in previous.difference(&membership.cells) {
                        leaves[*cell as usize] += 1;
                    }
                }
                for cell in &regions {
                    if cell.distance(walk.pose()) <= reach + limits.base_speed * JOIN_LEAD {
                        assert!(
                            membership.cells.contains(&cell.id),
                            "step {step}, cell {}",
                            cell.id
                        );
                    }
                }
                overlap |= membership.cells.len() == 2;
                walk.step(CONTROL_PERIOD.as_nanos() as u64, 1.);
            }
            assert!(overlap);
            assert_eq!(joins, [1, 1]);
            assert_eq!(leaves, if x < 0. { [1, 0] } else { [0, 1] });
        }
    }
}
