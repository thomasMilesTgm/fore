use fore::ballistic::Sample;
use fore::wire::Pose;
/// The conditional free-flight arc is advice, just like the arms' watched-robot pose.
/// It neither changes a published envelope nor grants permission to move.
pub fn direction(ball: Sample, target: Pose) -> Option<f32> {
    if ball.contact || ball.velocity[0] <= 0. || ball.position[0] > target.x + 1. {
        return None;
    }
    let mut lo = 0.;
    let mut hi = 2.;
    for _ in 0..24 {
        let mid = (lo + hi) / 2.;
        let (p, _, _) = fore::ballistic::flight(
            ball.position.map(f64::from),
            ball.velocity.map(f64::from),
            mid,
        )?;
        if p[0] < f64::from(target.x) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let conditional = Sample {
        free_until: f32::MAX,
        ..ball
    };
    let arc = conditional.sphere(lo, hi)?;
    // Deterministic tie-break; re-evaluate from every fresh sample.
    Some(if f64::from(target.y) >= arc.centre[1] {
        1.
    } else {
        -1.
    })
}

pub fn request(
    request: fore::local::Request,
    direction: f32,
) -> Result<fore::local::Request, fore::local::LocalError> {
    if direction != -1. && direction != 1. {
        return Err(fore::local::LocalError::Refused);
    }
    let distance = direction
        * (fore::model::RPO_WALKING_SPEED
            * (fore::dodge::PORTION_NS - fore::dodge::DISPATCH_NS) as f64
            / 1e9) as f32;
    fore::dodge::Portion::translate_y(request, distance)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn advisory_tracks_the_arc_without_granting_permission() {
        let ball = Sample {
            position: [0., 0., 0.05],
            velocity: [13.55, 0., 7.10],
            free_until: -0.,
            contact: false,
        };
        let target = Pose {
            x: 16.5,
            y: 0.,
            yaw: 0.,
        };
        assert_eq!(direction(ball, target), Some(1.));
        assert_eq!(direction(ball, Pose { y: -0.1, ..target }), Some(-1.));
        assert_eq!(direction(Sample::resting([0.; 3]), target), None);
    }
}
