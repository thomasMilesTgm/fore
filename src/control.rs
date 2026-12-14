//! Shared clearance scaling and control time bounds.
use std::time::Duration;

use crate::local::Answer;
use crate::time::NANOSECONDS_PER_SECOND;
pub const CONTROL_PERIOD: Duration = Duration::from_millis(10);
/// How far ahead a robot's plan looks, in milliseconds.
pub const HORIZON_MS: u16 = 200;
/// The gap to a neighbour's cone under which the controller stops the robot, in metres.
pub const MARGIN_M: f32 = 0.05;
/// The gap above which the controller lets the robot move at full speed, in metres.
pub const SLOW_DOWN_M: f32 = 0.15;
/// The longest one step moves the robot for, in nanoseconds: two control periods. A loop that
/// wakes later than that loses the time, so the robot never moves far on an old answer.
pub const MAX_STEP_NS: u64 = 2 * CONTROL_PERIOD_NS;

const CONTROL_PERIOD_NS: u64 = CONTROL_PERIOD.as_nanos() as u64;
pub fn limited(previous: f32, target: f32, max_step: f64) -> f32 {
    let wanted = f64::from(target) - f64::from(previous);
    if wanted.abs() <= max_step {
        return target;
    }
    let next = (f64::from(previous) + max_step.copysign(wanted)) as f32;
    // The differences of `f32`s are exact as `f64`. Rounding to `f32` can land up to half a
    // step of `f32` too far, and the value one nearer `previous` is then within.
    match (f64::from(next) - f64::from(previous)).abs() > max_step {
        true if wanted > 0. => next.next_down(),
        true => next.next_up(),
        false => next,
    }
}

/// The share of its full speed the controller allows: none at [`MARGIN_M`] or less and all of
/// it from [`SLOW_DOWN_M`], in proportion between. A certified retreat may move below
/// the margin, in proportion to its minimum clearance gain.
pub fn speed_scale(answer: Answer) -> f64 {
    speed_scale_with_stop(answer, MARGIN_M)
}

pub fn speed_scale_with_stop(answer: Answer, stop_gap: f32) -> f64 {
    match answer {
        Answer::NoNeighbours => 1.,
        Answer::Untrusted { .. } => 0.,
        Answer::Measured {
            gap_m,
            retreat_gain_m,
            ..
        } => {
            let share = (f64::from(gap_m) - f64::from(stop_gap))
                / (f64::from(SLOW_DOWN_M) - f64::from(MARGIN_M));
            // A gap that is not a number allows nothing.
            let retreat = if retreat_gain_m.is_finite() && retreat_gain_m > 0. {
                f64::from(retreat_gain_m / MARGIN_M).min(1.)
            } else {
                0.
            };
            (if share > 0. { share.min(1.) } else { 0. }).max(retreat)
        }
    }
}

pub fn seconds(ns: u64) -> f64 {
    ns as f64 / NANOSECONDS_PER_SECOND as f64
}
