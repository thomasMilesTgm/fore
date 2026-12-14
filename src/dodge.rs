//! Advisory selects a direction; a fresh all-neighbour projected query alone grants a portion.
use crate::local::Answer;
use crate::local::Request;
use crate::local::Waypoint;
use crate::wire::Pose;

pub const PORTION_NS: u64 = 40_000_000;
pub const REFRESH_NS: u64 = 20_000_000;
pub const DISPATCH_NS: u64 = 5_000_000;

/// One absolute timeline. No late answer, reconnect, or late wake can slide it forward.
#[derive(Clone, Copy, Debug)]
pub struct Portion {
    sampled_ns: u64,
    start: Pose,
    end: Pose,
    generation: u64,
}
impl Portion {
    pub fn translate_y(
        request: Request,
        distance: f32,
    ) -> Result<Request, crate::local::LocalError> {
        if !distance.is_finite() {
            return Err(crate::local::LocalError::Refused);
        }
        let start = Pose {
            x: request.pose[0],
            y: request.pose[1],
            yaw: request.pose[2],
        };
        let joints = &request.joints[..(request.joint_count as usize).min(crate::wire::MAX_JOINTS)];
        let mut end = start;
        end.y += distance;
        request.project(&[
            Waypoint::new(0, start, joints)?,
            Waypoint::new(DISPATCH_NS, start, joints)?,
            Waypoint::new(PORTION_NS, end, joints)?,
        ])
    }

    pub fn accept(
        request: &Request,
        answer: Answer,
        ready: bool,
        received_ns: u64,
        generation: u64,
    ) -> Option<Self> {
        if !ready
            || request.watch != 0
            || request.waypoint_count != 3
            || received_ns < request.sampled_ns
            || received_ns - request.sampled_ns >= DISPATCH_NS
            || !matches!(answer, Answer::Measured { gap_m, .. } if gap_m.is_finite() && gap_m > 0.)
        {
            return None;
        }
        let pose = |p: [f32; 3]| Pose {
            x: p[0],
            y: p[1],
            yaw: p[2],
        };
        Some(Self {
            sampled_ns: request.sampled_ns,
            start: pose(request.pose),
            end: pose(request.waypoints[2].pose),
            generation,
        })
    }

    /// Expiry holds the current pose, never jumps to a missed endpoint.
    pub fn pose(&self, now_ns: u64, generation: u64) -> Option<Pose> {
        let age = now_ns.checked_sub(self.sampled_ns)?;
        if age > PORTION_NS || generation != self.generation {
            return None;
        }
        let t = age.saturating_sub(DISPATCH_NS) as f32 / (PORTION_NS - DISPATCH_NS) as f32;
        Some(Pose {
            y: self.start.y + t * (self.end.y - self.start.y),
            ..self.start
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_ready_positive_timely_all_neighbour_replies_authorise() {
        let state = crate::wire::State {
            model: crate::wire::Model::Target,
            model_id: [0; 32],
            cell: 0,
            pose: Pose {
                x: 16.5,
                y: 0.,
                yaw: 0.,
            },
            horizon_ms: 40,
            joints: vec![],
            plan: vec![],
            ballistic: None,
            box_event: None,
        };
        let request = Portion::translate_y(Request::new(1, 100, &state).unwrap(), 0.0175).unwrap();
        let answer = |gap_m| Answer::Measured {
            gap_m,
            neighbour: 21,
            neighbour_age_ns: 20_000_000,
            retreat_gain_m: 0.,
            watched_pose: None,
        };
        assert!(Portion::accept(&request, answer(0.1), true, 101, 1).is_some());
        for gap in [0., -0.1, f32::NAN, f32::INFINITY] {
            assert!(Portion::accept(&request, answer(gap), true, 101, 1).is_none());
        }
        assert!(Portion::accept(&request, answer(0.1), false, 101, 1).is_none());
        assert!(Portion::accept(&request, answer(0.1), true, 100 + DISPATCH_NS, 1).is_none());
        assert!(Portion::accept(&request, Answer::NoNeighbours, true, 101, 1).is_none());
        assert!(
            Portion::accept(
                &Request {
                    watch: 22,
                    ..request
                },
                answer(0.1),
                true,
                101,
                1
            )
            .is_none()
        );
    }
    #[test]
    fn permission_expires_and_does_not_survive_reconnect() {
        let p = Portion {
            sampled_ns: 100,
            start: Pose {
                x: 0.,
                y: 0.,
                yaw: 0.,
            },
            end: Pose {
                x: 0.,
                y: 0.0175,
                yaw: 0.,
            },
            generation: 7,
        };
        assert_eq!(p.pose(100 + DISPATCH_NS, 7).unwrap().y, 0.);
        assert!(p.pose(100 + REFRESH_NS, 7).unwrap().y > 0.);
        assert!(p.pose(100 + PORTION_NS + 1, 7).is_none());
        assert!(p.pose(100 + REFRESH_NS, 8).is_none());
        assert!(p.pose(99, 7).is_none());
    }
}
