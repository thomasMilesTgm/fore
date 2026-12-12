//! The claim check: is a robot inside the space a neighbor thinks it could be in?
//!
//! Points are placed along each link's centre line at the robot's true pose. Capsule `i` belongs
//! to link `i`, and a link's meshes are within its table radius of its centre line. So the link's
//! meshes are inside the grown capsule where every point is at least that radius inside it.

use golf::spaces::Isometry3;
use golf::spaces::Vector3;
use golf::spaces::segment_distance;

use crate::bounds::Capsule;
use crate::cone::LinkCone;

/// How far inside its grown capsule one link is, in metres. Negative means outside.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Margin {
    /// For the link's meshes: the claim.
    pub mesh: f64,
    /// For the link's centre line alone.
    pub centre_line: f64,
}

/// The margin of every link, in the order of the tree's links.
///
/// `frames` are the links' true frames, `capsules` what a neighbor holds for them, and
/// `age_seconds` how old the neighbor takes them to be. The three slices have one entry per link.
pub fn margins(
    links: &[LinkCone],
    frames: &[Isometry3],
    capsules: &[Capsule],
    age_seconds: f32,
) -> impl Iterator<Item = Margin> {
    margins_with_radius(links, frames, capsules, move |capsule| {
        f64::from(capsule.radius_after(age_seconds))
    })
}

pub fn cap_margins(
    links: &[LinkCone],
    frames: &[Isometry3],
    capsules: &[Capsule],
    elapsed_ns: u64,
) -> impl Iterator<Item = (Margin, Margin)> {
    let ppm = u128::from(crate::clock::MAX_DRIFT_PPM);
    let scaled = u128::from(elapsed_ns) * 1_000_000;
    let lower_ns = scaled / (1_000_000 + ppm);
    let upper_ns = scaled.div_ceil(1_000_000 - ppm);
    let lower = ((lower_ns as f64).next_down() / 1e9).next_down().max(0.);
    let upper = ((upper_ns as f64).next_up() / 1e9).next_up();
    let grow = move |capsule: &Capsule, lower_bound: bool| {
        let radius = f64::from(capsule.radius);
        if capsule.speed == 0. || elapsed_ns == 0 {
            return radius;
        }
        let speed = f64::from(capsule.speed);
        if lower_bound {
            (radius + (speed * lower).next_down()).next_down()
        } else {
            (radius + (speed * upper).next_up()).next_up()
        }
    };
    margins_with_radius(links, frames, capsules, move |capsule| grow(capsule, true)).zip(
        margins_with_radius(links, frames, capsules, move |capsule| grow(capsule, false)),
    )
}

fn margins_with_radius(
    links: &[LinkCone],
    frames: &[Isometry3],
    capsules: &[Capsule],
    radius: impl Fn(&Capsule) -> f64,
) -> impl Iterator<Item = Margin> {
    links
        .iter()
        .zip(frames)
        .zip(capsules)
        .map(move |((link, frame), capsule)| {
            let segment =
                [capsule.a, capsule.b].map(|point| Vector3::from_array(point.map(f64::from)));
            let farthest = [frame.translation, *frame * link.far_end]
                .into_iter()
                .map(|point| segment_distance(&segment, point))
                .fold(0., f64::max);
            let centre_line = radius(capsule) - farthest;
            Margin {
                mesh: centre_line - f64::from(link.table_radius),
                centre_line,
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A link 1 m long along X whose meshes are within 0.25 m of it.
    fn links() -> Vec<LinkCone> {
        let scene = crate::bridge::scene::fixtures::two_spinners();
        let mut links = scene.models[0].cones.links()[1..].to_vec();
        links[0].table_radius = 0.25;
        links
    }
    /// Holds the test link at the origin, and grows to 0.75 m in half a second.
    const HELD: Capsule = Capsule {
        a: [0.; 3],
        b: [1., 0., 0.],
        radius: 0.25,
        speed: 1.,
    };
    const AGE: f32 = 0.5;

    fn margin_at(sideways: f32) -> Margin {
        let frame = Isometry3::from_translation(Vector3::new(0., f64::from(sideways), 0.));
        let margins = margins(&links(), &[frame], &[HELD], AGE).collect::<Vec<_>>();
        assert_eq!(margins.len(), 1);
        margins[0]
    }

    #[test]
    fn clock_uncertainty_separates_pass_band_and_violation() {
        let classify = |offset| {
            let frame = Isometry3::from_translation(Vector3::new(0., offset, 0.));
            let links = links();
            let (lower, upper) = cap_margins(&links, &[frame], &[HELD], 1_000_000_000)
                .next()
                .expect("one link");
            if upper.mesh < 0. {
                "violation"
            } else if lower.mesh >= 0. {
                "pass"
            } else {
                "uncertain"
            }
        };
        assert_eq!(classify(0.999), "pass");
        assert_eq!(classify(1.), "uncertain");
        assert_eq!(classify(1.0001), "uncertain");
        assert_eq!(classify(1.001), "violation");
    }

    #[test]
    fn link_whose_meshes_just_touch_the_grown_capsule_is_inside() {
        assert_eq!(
            margin_at(0.5),
            Margin {
                mesh: 0.,
                centre_line: 0.25
            }
        );
    }

    #[test]
    fn link_one_step_further_out_is_outside_by_that_step() {
        const STEP: f64 = 1. / 16_777_216.;
        assert_eq!(STEP, f64::from(0.5_f32.next_up()) - 0.5);
        assert_eq!(
            margin_at(0.5_f32.next_up()),
            Margin {
                mesh: -STEP,
                centre_line: 0.25 - STEP
            }
        );
    }

    #[test]
    fn centre_line_can_be_inside_while_the_meshes_are_not() {
        assert_eq!(
            margin_at(0.75),
            Margin {
                mesh: -0.25,
                centre_line: 0.
            }
        );
    }

    #[test]
    fn far_end_decides_for_a_link_turned_away_from_its_capsule() {
        // Turned a quarter turn about Z at the origin: the far end is 1 m off the capsule's
        // start.
        let frame = Isometry3::from_rotation(golf::spaces::Rotation3::from_rotation_z(
            std::f64::consts::FRAC_PI_2,
        ));
        let margins = margins(&links(), &[frame], &[HELD], AGE).collect::<Vec<_>>();
        assert_eq!(margins[0].centre_line, 0.75 - 1.);
    }
}
