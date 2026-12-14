//! The JSON the bridge and the viewer exchange. `docs/design.md` describes each message.
//!
//! Units are metres, radians and milliseconds, in the world frame, Z up. Every number sent is
//! finite: JSON has no infinity.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde::Serialize;
use serde::Serializer;

use crate::bridge::DelayCommand;
use crate::bridge::scene::Cell;

pub const MAX_DELAY_MS: u32 = 200;

const NS_PER_US: u64 = 1_000;
const US_PER_MS: f64 = 1e3;
pub(crate) const MM_PER_M: f64 = 1e3;
const UM_PER_M: f64 = 1e6;

pub fn milliseconds(ns: u64) -> f64 {
    (ns / NS_PER_US) as f64 / US_PER_MS
}

pub fn millimetres(metres: f64) -> Option<f64> {
    let millimetres = (metres * UM_PER_M).round() / (UM_PER_M / MM_PER_M);
    millimetres.is_finite().then_some(millimetres)
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Hello {
    pub hello: Scene,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Fixture {
    pub name: &'static str,
    pub points: Vec<[f64; 3]>,
    pub triangles: Vec<[u32; 3]>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Scene {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fixtures: Vec<Fixture>,
    pub claim_check: &'static str,
    pub models: BTreeMap<&'static str, Model>,
    pub robots: Vec<Robot>,
    pub cells: Vec<Cell>,
    pub rate_hz: u32,
    pub max_delay_ms: u32,
    pub simulated: bool,
    pub fault: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Model {
    pub joints: Vec<String>,
    pub links: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Robot {
    pub id: u32,
    pub name: String,
    pub model: &'static str,
    pub cell: u8,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Frame {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub box_event: Option<crate::wire::BoxEvent>,
    pub t: f64,
    pub truth: Vec<Truth>,
    pub twins: Vec<Twin>,
    pub views: Vec<View>,
    pub metrics: Metrics,
    pub violations: Vec<Violation>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Truth {
    pub members: Vec<u8>,
    pub id: u32,
    pub name: String,
    pub model: &'static str,
    pub cell: u8,
    pub status: Status,
    pub pose: Pose,
    pub joints: Joints,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Live,
    Stale,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Pose {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub yaw: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Joints(pub Vec<(String, f32)>);

impl Serialize for Joints {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(self.0.iter().map(|(name, position)| (name, position)))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Twin {
    pub id: u32,
    pub seq: u32,
    pub capsules: Vec<Capsule>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Capsule {
    pub a: [f32; 3],
    pub b: [f32; 3],
    pub radius: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speed: Option<f32>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct View {
    pub viewer: u32,
    pub neighbors: Vec<Neighbor>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Neighbor {
    /// Conditional free-flight advice, never a permission envelope.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trajectory_cone: Option<TrajectoryCone>,
    pub id: u32,
    pub seq: u32,
    pub bounded: bool,
    pub age_ms: Option<f64>,
    pub envelope_age_ms: Option<f64>,
    pub envelope_seq: u32,
    pub delay_ms: Option<f64>,
    pub injected_ms: f64,
    pub gap_mm: Option<f64>,
    pub capsules: Vec<Capsule>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Metrics {
    pub cap_passed: u64,
    pub cap_uncertain: u64,
    pub leaves: u64,
    pub belief_violations: u64,
    pub belief_uncertain: u64,
    pub belief_passed: u64,
    pub dropped: u64,
    pub checked: u64,
    pub violations: u64,
    pub unchecked: u64,
    pub worst_margin_mm: Option<f64>,
    pub messages_per_s: u32,
    pub invalid: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Violation {
    pub viewer: u32,
    pub robot: u32,
    pub link: String,
    pub count: u64,
    pub worst_mm: f64,
    pub last_t: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Command {
    Delay { robot: u32, ms: f64 },
}

#[derive(Debug, thiserror::Error)]
pub enum CommandError {
    #[error("not a command the bridge knows: {0}")]
    Unknown(#[from] serde_json::Error),
}

pub fn parse_command(text: &str) -> Result<DelayCommand, CommandError> {
    let Command::Delay { robot, ms } = serde_json::from_str(text)?;
    Ok(DelayCommand {
        robot,
        // A float to integer cast saturates, and the rounded value is whole.
        hold_ms: (ms.round().clamp(0., f64::from(MAX_DELAY_MS))) as u32,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delay_command_is_read_and_rounded() {
        let command = parse_command(r#"{ "delay": { "robot": 3, "ms": 79.6 } }"#)
            .expect("the command is well formed");
        assert_eq!(
            command,
            DelayCommand {
                robot: 3,
                hold_ms: 80
            }
        );
    }

    #[test]
    fn delay_is_held_within_its_range() {
        let hold = |ms: &str| {
            parse_command(&format!(r#"{{"delay":{{"robot":1,"ms":{ms}}}}}"#))
                .expect("the command is well formed")
                .hold_ms
        };
        assert_eq!(hold("200"), 200);
        assert_eq!(hold("200.6"), 200);
        assert_eq!(hold("1e300"), 200);
        assert_eq!(hold("-5"), 0);
    }

    #[test]
    fn anything_else_is_refused() {
        let refused = [
            "",
            "delay",
            r#"{"delay":{"robot":1}}"#,
            r#"{"delay":{"robot":-1,"ms":5}}"#,
            r#"{"delay":{"robot":"arm","ms":5}}"#,
            r#"{"reboot":{"robot":1}}"#,
        ];
        refused.iter().for_each(|text| {
            assert!(
                matches!(parse_command(text), Err(CommandError::Unknown(_))),
                "{text}"
            );
        });
    }

    #[test]
    fn times_and_lengths_keep_microseconds_and_micrometres() {
        assert_eq!(milliseconds(3_123_999), 3.123);
        assert_eq!(millimetres(0.012_345_678), Some(12.346));
        assert_eq!(millimetres(-0.5), Some(-500.));
        assert_eq!(millimetres(f64::INFINITY), None);
        assert_eq!(millimetres(f64::NAN), None);
    }
}

/// Conditional flight, sampled from the held state's current age. Display only.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TrajectoryCone {
    /// Seconds since the state sample, then world x/y/z and radius in metres.
    pub samples: Vec<[f64; 5]>,
    pub end: &'static str,
}

pub fn trajectory_cone(ball: crate::ballistic::Sample, age: f64) -> Option<TrajectoryCone> {
    if ball.contact || !age.is_finite() || age < 0. {
        return None;
    }
    // Like projected clearance, evaluate the conditional contact-free sphere. This
    // visualization is not an extension of the sender's contact-free promise.
    let flight = crate::ballistic::Sample {
        free_until: f32::MAX,
        ..ball
    };
    let round = |v: f64| (v * 1000.).round() / 1000.;
    let mut samples = Vec::new();
    for i in 0..=400 {
        let mut t = age + f64::from(i) * 0.025;
        let mut sphere = flight.sphere(t, t)?;
        // An observation exactly at launch height is not the returning ground contact.
        let launching = i == 0 && age == 0. && ball.velocity[2] > 0.;
        if sphere.centre[2] <= crate::ballistic::RADIUS && !launching {
            if i == 0 {
                return None;
            }
            let mut lo = t - 0.025;
            let mut hi = t;
            for _ in 0..16 {
                let mid = (lo + hi) / 2.;
                if flight.sphere(mid, mid)?.centre[2] > crate::ballistic::RADIUS {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            t = hi;
            sphere = flight.sphere(t, t)?;
            samples.push([
                round(t),
                round(sphere.centre[0]),
                round(sphere.centre[1]),
                round(sphere.centre[2]),
                round(sphere.radius),
            ]);
            return Some(TrajectoryCone {
                samples,
                end: "ground",
            });
        }
        samples.push([
            round(t),
            round(sphere.centre[0]),
            round(sphere.centre[1]),
            round(sphere.centre[2]),
            round(sphere.radius),
        ]);
    }
    Some(TrajectoryCone {
        samples,
        end: "limit",
    })
}

#[cfg(test)]
mod trajectory_tests {
    use super::*;

    #[test]
    fn trajectory_uses_aged_ballistic_spheres_and_reaches_ground() {
        let ball = crate::ballistic::Sample {
            position: [0., 0., 0.1],
            velocity: [15., 0., 5.],
            free_until: -0.,
            contact: false,
        };
        let cone = trajectory_cone(ball, 0.1).unwrap();
        assert_eq!(cone.end, "ground");
        assert!(cone.samples.len() < 401);
        let flight = crate::ballistic::Sample {
            free_until: f32::MAX,
            ..ball
        };
        for sample in &cone.samples[..cone.samples.len() - 1] {
            let sphere = flight.sphere(sample[0], sample[0]).unwrap();
            assert!((sample[1] - sphere.centre[0]).abs() <= 0.0005);
            assert!((sample[4] - sphere.radius).abs() <= 0.0005);
        }
        assert_eq!(cone.samples[0][0], 0.1);
        assert_eq!(cone.samples[1][0], 0.125);
        assert_eq!(cone.samples.last().unwrap()[3], 0.021);
        assert!(cone.samples.last().unwrap()[4] > cone.samples[0][4]);
        assert!(trajectory_cone(crate::ballistic::Sample::resting([0.; 3]), 0.).is_none());
        assert!(trajectory_cone(ball, 10.).is_none());
        let launch = crate::ballistic::Sample {
            position: [0., 0., crate::ballistic::RADIUS as f32],
            ..ball
        };
        assert!(trajectory_cone(launch, 0.).unwrap().samples.len() > 2);
    }
}
