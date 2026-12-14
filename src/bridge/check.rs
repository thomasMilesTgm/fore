//! Certified per-link displacement compared with the permitted age growth.

use crate::bounds::MAX_BOUND_CAPSULES;
use crate::bounds::MM_PER_METRE;
use crate::bounds::OwnedState;
use crate::bounds::TwinError;
use crate::bounds::growth;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Margin {
    pub metres: f64,
}

pub struct Claim {
    pub cap: (Margin, Margin),
    pub belief: Margin,
    pub speed: f64,
}

pub fn claims(
    held: &OwnedState,
    truth: &OwnedState,
    elapsed_ns: u64,
    belief_age: f32,
) -> Result<Vec<Claim>, TwinError> {
    if let Some(ball) = held.ballistic {
        let actual = truth.ballistic.ok_or(TwinError::ModelMismatch)?;
        let t = elapsed_ns as f64 / 1e9;
        let drift = crate::clock::MAX_DRIFT_PPM as f64 / 1e6;
        let lo = (t / (1. + drift)).next_down().max(0.);
        let hi = (t / (1. - drift)).next_up();
        let p = actual.position.map(f64::from);
        let margin = |sphere: crate::ballistic::Sphere| {
            sphere.radius - crate::ballistic::RADIUS - crate::ballistic::distance(p, sphere.centre)
        };
        let sphere = ball.sphere(lo, hi).ok_or(TwinError::ModelMismatch)?;
        let mut upper = margin(sphere);
        let first = ball.sphere(lo, lo).ok_or(TwinError::ModelMismatch)?;
        let travel = if ball.contact || lo > ball.contact_free_until() {
            0.
        } else {
            (crate::ballistic::norm(ball.velocity.map(f64::from))
                + crate::ballistic::norm(crate::ballistic::GRAVITY) * hi)
                * (hi - lo)
        };
        // Numerical centres need not move continuously when the step count changes.
        // Remove twice the first centre's error: future spheres add their own error.
        let integration = if !ball.contact && lo <= ball.contact_free_until() {
            crate::ballistic::flight(
                ball.position.map(f64::from),
                ball.velocity.map(f64::from),
                lo,
            )
            .ok_or(TwinError::ModelMismatch)?
            .2
        } else {
            0.
        };
        let mut lower = (margin(first) - travel - 2. * integration).next_down();
        // Crossing the expiry changes the centre; do not certify every possible clock age.
        if !ball.contact && lo <= ball.contact_free_until() && hi > ball.contact_free_until() {
            lower = f64::NEG_INFINITY;
        }
        // A new contact cannot retroactively revoke the old sample's free-flight promise.
        if actual.contact && !ball.contact && hi < ball.contact_free_until() {
            lower = -1.;
            upper = -1.;
        }
        // Containment alone can miss an energy-adding impulse before displacement is visible.
        if ball.passive_contacts()
            && crate::ballistic::norm(actual.velocity.map(f64::from)) > ball.passive_speed_bound(hi)
        {
            lower = -1.;
            upper = -1.;
        }
        let belief = if belief_age == f32::INFINITY {
            f64::INFINITY
        } else {
            margin(
                ball.sphere(0., f64::from(belief_age))
                    .ok_or(TwinError::ModelMismatch)?,
            )
        };
        return Ok(vec![Claim {
            cap: (Margin { metres: lower }, Margin { metres: upper }),
            belief: Margin { metres: belief },
            speed: crate::ballistic::SPEED_CAP,
        }]);
    }
    let model = held.borrow_owner();
    let mut displacement = [0.; MAX_BOUND_CAPSULES];
    let displacement = &mut displacement[..model.speeds.len()];
    held.borrow_dependent()
        .displacement_bounds(truth.borrow_dependent(), displacement)?;
    let ppm = u128::from(crate::clock::MAX_DRIFT_PPM);
    let scaled = u128::from(elapsed_ns) * 1_000_000;
    let lower_ns = scaled / (1_000_000 + ppm);
    let upper_ns = scaled.div_ceil(1_000_000 - ppm);
    let lower = ((lower_ns as f64).next_down() / 1e9).next_down().max(0.);
    let upper = ((upper_ns as f64).next_up() / 1e9).next_up();
    Ok(model
        .speeds
        .iter()
        .enumerate()
        .map(|(link, &speed)| {
            // Equal source inputs along the ancestry prove zero motion without placement rounding.
            let distance = if held.same_link_inputs(truth, link) {
                0.
            } else {
                displacement[link]
            };
            let margin = |growth: f64| Margin {
                metres: (growth - distance) / MM_PER_METRE,
            };
            let cap_growth = |lower_bound| {
                if speed == 0. || elapsed_ns == 0 {
                    return 0.;
                }
                if lower_bound {
                    (speed * lower).next_down()
                } else {
                    (speed * upper).next_up()
                }
            };
            Claim {
                cap: (margin(cap_growth(true)), margin(cap_growth(false))),
                belief: margin(growth(speed, belief_age)),
                speed: speed / MM_PER_METRE,
            }
        })
        .collect())
}

impl OwnedState {
    fn same_link_inputs(&self, other: &Self, link: usize) -> bool {
        let (Some((pose, joints)), Some((other_pose, other_joints))) =
            (&self.sample, &other.sample)
        else {
            return false;
        };
        if pose != other_pose {
            return false;
        }
        let model = self.borrow_owner();
        let mut ancestor = Some(link);
        while let Some(index) = ancestor {
            if model.robot.links()[index].mimic().is_some() && joints != other_joints {
                return false;
            }
            if let Some(wire) = model.wire_indices[index]
                && joints[wire] != other_joints[wire]
            {
                return false;
            }
            ancestor = model.robot.links()[index].parent();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bounds::Shape;
    use crate::model::Limits;
    use crate::model::LinkSize;
    use crate::model::Sizes;
    use crate::wire::Model;
    use crate::wire::Pose;

    #[test]
    fn rounded_equal_placements_do_not_erase_joint_motion() {
        const URDF: &str = "<robot name='slide'><link name='base'/><link name='tip'>
            <collision><geometry><box size='0.01 0.01 0.01'/></geometry></collision></link>
            <joint name='slide' type='prismatic'><parent link='base'/><child link='tip'/>
            <origin xyz='1 0 0'/><axis xyz='1 0 0'/>
            <limit lower='0' upper='1' velocity='1'/></joint></robot>";
        const SIZES: Sizes = Sizes {
            base_height: 0.,
            links: &[
                LinkSize::new("base", 0.01, 0.01, None),
                LinkSize::new("tip", 0.01, 0.01, None),
            ],
        };
        const SUB_PLACEMENT_MOTION: f32 = 1e-18;
        let shape = Shape::new(Model::RebotArm, URDF, &SIZES, &Limits::of(Model::RebotArm))
            .expect("sliding box");
        let pose = Pose {
            x: 0.,
            y: 0.,
            yaw: 0.,
        };
        let held = shape.positioned(pose, &[0.]).expect("held state");
        let truth = shape
            .positioned(pose, &[SUB_PLACEMENT_MOTION])
            .expect("moved state");
        assert_eq!(
            held.borrow_dependent()
                .placements()
                .expect("held placements"),
            truth
                .borrow_dependent()
                .placements()
                .expect("truth placements")
        );
        assert!(
            claims(&held, &truth, 0, 0.).expect("same model")[1]
                .belief
                .metres
                <= -f64::from(SUB_PLACEMENT_MOTION)
        );
    }

    #[test]
    fn large_yaw_box_is_refused_before_displacement_certification() {
        const URDF: &str = "<robot name='box'><link name='base'><collision>
            <origin xyz='0.1 0 0'/><geometry><box size='0.01 0.01 0.01'/></geometry>
            </collision></link></robot>";
        const SIZES: Sizes = Sizes {
            base_height: 0.,
            links: &[LinkSize::new("base", 0.01, 0.11, None)],
        };
        let shape = Shape::new(Model::RebotArm, URDF, &SIZES, &Limits::of(Model::RebotArm))
            .expect("offset box");
        assert!(matches!(
            shape.positioned(
                Pose {
                    x: 0.,
                    y: 0.,
                    yaw: f32::from_bits(0x60d5d494)
                },
                &[]
            ),
            Err(TwinError::AngleRange)
        ));
    }

    #[test]
    fn displacement_check_covers_geometry_and_is_independent_of_world_origin() {
        const URDF: &str = "<robot name='box'><link name='base'><collision><geometry>
            <box size='1 1 1'/></geometry></collision></link></robot>";
        const SIZES: Sizes = Sizes {
            base_height: 0.,
            links: &[LinkSize::new("base", 1., 1., None)],
        };
        let shape = Shape::new(
            Model::RebotArm,
            URDF,
            &SIZES,
            &Limits {
                base_speed: 1.,
                base_turn_rate: 0.,
                joint_turn_rate: 0.,
            },
        )
        .expect("box model");
        for x in [0., 1_048_576.] {
            let held = shape
                .positioned(Pose { x, y: 0., yaw: 0. }, &[])
                .expect("held box");
            for (distance, inside) in [(0.5, true), (1.5, false)] {
                let truth = shape
                    .positioned(
                        Pose {
                            x,
                            y: distance,
                            yaw: 0.,
                        },
                        &[],
                    )
                    .expect("translated box");
                let result = claims(&held, &truth, 1_000_000_000, 1.).expect("same model");
                assert_eq!(result.len(), 1);
                assert_eq!(result[0].belief.metres >= 0., inside);
                assert_eq!(result[0].cap.0.metres >= 0., inside);
                assert_eq!(result[0].cap.1.metres >= 0., inside);
                assert!(
                    claims(&held, &truth, 0, 0.).expect("zero age")[0]
                        .belief
                        .metres
                        < 0.
                );
            }
            let unchanged = shape
                .positioned(Pose { x, y: 0., yaw: 0. }, &[])
                .expect("same placement");
            assert_eq!(
                claims(&held, &unchanged, 0, 0.).expect("same pose")[0]
                    .belief
                    .metres,
                0.
            );
        }
    }
}
