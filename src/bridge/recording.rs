use std::io::Read;
use std::io::Write;

use flate2::Compression;
use flate2::read::MultiGzDecoder;
use flate2::write::GzEncoder;
use serde_json::Value;

use crate::bridge::world::FRAME_RATE_HZ;
use crate::time::NANOSECONDS_PER_SECOND;

// Three decimal places in metres, radians and speeds.
const SPATIAL_SCALE: f64 = 1000.;
// Four decimal places in seconds.
const TIME_SCALE: f64 = 10_000.;
// One decimal place in millimetres and milliseconds.
const MILLI_SCALE: f64 = 10.;
const SINGLE_FRAME_SECONDS: f64 = 1. / FRAME_RATE_HZ as f64;
const MAX_DECODED_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum RecordingError {
    #[error("recording I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("recording JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid recording: {0}")]
    Invalid(&'static str),
    #[error("invalid recording frame {index}: {reason}")]
    Frame { index: usize, reason: &'static str },
}

pub fn rounded(mut value: Value) -> Value {
    fn visit(value: &mut Value, key: &str) {
        match value {
            Value::Object(fields) => fields.iter_mut().for_each(|(key, v)| visit(v, key)),
            Value::Array(values) => values.iter_mut().for_each(|v| visit(v, key)),
            Value::Number(_) if key == "worst_margin_mm" => {}
            Value::Number(number) if number.is_f64() => {
                let scale = if key.ends_with("_ms") || key.ends_with("_mm") {
                    MILLI_SCALE
                } else if key == "t" || key == "last_t" {
                    TIME_SCALE
                } else {
                    SPATIAL_SCALE
                };
                if let Some(n) = number.as_f64() {
                    *value = Value::from((n * scale).round() / scale);
                }
            }
            _ => {}
        }
    }
    visit(&mut value, "");
    value
}

pub struct Recorder<W: Write> {
    output: GzEncoder<W>,
    period_ns: u64,
    next_ns: u64,
}

impl<W: Write> Recorder<W> {
    pub fn new(output: W, hello: &str, hz: u32) -> Result<Self, RecordingError> {
        if !(1..=FRAME_RATE_HZ).contains(&hz) {
            return Err(RecordingError::Invalid("record rate must be 1 to 20 Hz"));
        }
        let mut output = GzEncoder::new(output, Compression::default());
        writeln!(output, "{hello}")?;
        Ok(Self {
            output,
            period_ns: NANOSECONDS_PER_SECOND / u64::from(hz),
            next_ns: 0,
        })
    }

    pub fn due(&self, now_ns: u64) -> bool {
        now_ns >= self.next_ns
    }

    pub fn frame(&mut self, now_ns: u64, frame: &str) -> Result<bool, RecordingError> {
        if now_ns < self.next_ns {
            return Ok(false);
        }
        writeln!(self.output, "{frame}")?;
        self.next_ns += self.period_ns * ((now_ns - self.next_ns) / self.period_ns + 1);
        Ok(true)
    }

    pub fn finish(self) -> Result<W, RecordingError> {
        Ok(self.output.finish()?)
    }
}

pub struct Recording {
    pub hello: String,
    pub frames: Vec<(f64, String)>,
}

impl Recording {
    pub fn read(input: impl Read) -> Result<Self, RecordingError> {
        let mut text = String::new();
        MultiGzDecoder::new(input)
            .take(MAX_DECODED_BYTES + 1)
            .read_to_string(&mut text)?;
        if text.len() as u64 > MAX_DECODED_BYTES {
            return Err(RecordingError::Invalid("decoded size exceeds 256 MiB"));
        }
        let mut lines = text.lines();
        let hello = lines
            .next()
            .ok_or(RecordingError::Invalid("missing hello"))?;
        let greeting: Value = serde_json::from_str(hello)?;
        if !valid(&greeting["hello"], "hello") {
            return Err(RecordingError::Invalid("missing scene"));
        }
        let frames = lines
            .enumerate()
            .map(|(index, line)| {
                let invalid = |reason| RecordingError::Frame {
                    index: index + 1,
                    reason,
                };
                let frame: Value =
                    serde_json::from_str(line).map_err(|_| invalid("invalid JSON"))?;
                if !valid(&frame, "frame") {
                    return Err(invalid("invalid nested fields"));
                }
                let t = frame["t"].as_f64().ok_or_else(|| invalid("invalid time"))?;
                Ok((t, line.to_owned()))
            })
            .collect::<Result<Vec<_>, RecordingError>>()?;
        if frames.is_empty() {
            return Err(RecordingError::Invalid("missing frames"));
        }
        if let Some(index) = frames.windows(2).position(|pair| pair[0].0 >= pair[1].0) {
            return Err(RecordingError::Frame {
                index: index + 2,
                reason: "time must increase",
            });
        }
        Ok(Self {
            hello: hello.to_owned(),
            frames,
        })
    }

    pub fn duration(&self) -> f64 {
        let first = self.frames[0].0;
        let last = self.frames[self.frames.len() - 1].0;
        let tail = if self.frames.len() > 1 {
            last - self.frames[self.frames.len() - 2].0
        } else {
            SINGLE_FRAME_SECONDS
        };
        last - first + tail
    }

    pub fn frame_at(&self, elapsed: f64) -> usize {
        let time = self.frames[0].0 + elapsed.rem_euclid(self.duration());
        self.frames
            .partition_point(|(t, _)| *t <= time)
            .saturating_sub(1)
    }
}

fn valid(value: &Value, kind: &str) -> bool {
    let number = || value.as_f64().is_some_and(f64::is_finite);
    let fields: &[(&str, &str)] = match kind {
        "number" => return number(),
        "positive" => return value.as_f64().is_some_and(|v| v.is_finite() && v >= 0.),
        "rate" => return value.as_f64().is_some_and(|v| v.is_finite() && v > 0.),
        "uint" => return value.as_u64().is_some(),
        "string" => return value.is_string(),
        "bool" => return value.is_boolean(),
        "nullable" => return value.is_null() || number(),
        "vector" => {
            return value
                .as_array()
                .is_some_and(|v| v.len() == 3 && v.iter().all(|v| valid(v, "number")));
        }
        "status" => return matches!(value.as_str(), Some("live" | "stale")),
        "numbers" | "models" => {
            return value.as_object().is_some_and(|v| {
                let item = if kind == "models" { "model" } else { "number" };
                v.values().all(|v| valid(v, item))
            });
        }
        "strings" => {
            return value
                .as_array()
                .is_some_and(|v| v.iter().all(|v| valid(v, "string")));
        }
        "uints" => {
            return value
                .as_array()
                .is_some_and(|v| v.iter().all(|v| valid(v, "uint")));
        }
        "capsules" => {
            return value
                .as_array()
                .is_some_and(|v| v.iter().all(|v| valid(v, "capsule")));
        }
        "neighbors" => {
            return value
                .as_array()
                .is_some_and(|v| v.iter().all(|v| valid(v, "neighbor")));
        }
        "truths" => {
            return value
                .as_array()
                .is_some_and(|v| v.iter().all(|v| valid(v, "truth")));
        }
        "twins" => {
            return value
                .as_array()
                .is_some_and(|v| v.iter().all(|v| valid(v, "twin")));
        }
        "views" => {
            return value
                .as_array()
                .is_some_and(|v| v.iter().all(|v| valid(v, "view")));
        }
        "violations" => {
            return value
                .as_array()
                .is_some_and(|v| v.iter().all(|v| valid(v, "violation")));
        }
        "robots" => {
            return value
                .as_array()
                .is_some_and(|v| v.iter().all(|v| valid(v, "robot")));
        }
        "cells" => {
            return value
                .as_array()
                .is_some_and(|v| v.iter().all(|v| valid(v, "cell")));
        }
        "pose" => &[
            ("x", "number"),
            ("y", "number"),
            ("z", "number"),
            ("yaw", "number"),
        ],
        "capsule" => &[
            ("a", "vector"),
            ("b", "vector"),
            ("radius", "positive"),
            ("speed", "optional_positive"),
        ],
        "robot" => &[
            ("id", "uint"),
            ("name", "string"),
            ("model", "string"),
            ("cell", "uint"),
        ],
        "cell" => &[
            ("id", "uint"),
            ("name", "string"),
            ("x", "number"),
            ("y", "number"),
            ("w", "number"),
            ("d", "number"),
        ],
        "model" => &[("joints", "strings"), ("links", "strings")],
        "neighbor" => &[
            ("id", "uint"),
            ("seq", "uint"),
            ("bounded", "bool"),
            ("age_ms", "nullable"),
            ("delay_ms", "nullable"),
            ("injected_ms", "positive"),
            ("gap_mm", "nullable"),
            ("capsules", "capsules"),
        ],
        "view" => &[("viewer", "uint"), ("neighbors", "neighbors")],
        "twin" => &[("id", "uint"), ("seq", "uint"), ("capsules", "capsules")],
        "truth" => &[
            ("id", "uint"),
            ("name", "string"),
            ("model", "string"),
            ("cell", "uint"),
            ("members", "uints"),
            ("status", "status"),
            ("pose", "pose"),
            ("joints", "numbers"),
        ],
        "violation" => &[
            ("viewer", "uint"),
            ("robot", "uint"),
            ("link", "string"),
            ("count", "uint"),
            ("worst_mm", "number"),
            ("last_t", "number"),
        ],
        "metrics" => &[
            ("cap_passed", "uint"),
            ("cap_uncertain", "uint"),
            ("leaves", "uint"),
            ("belief_violations", "uint"),
            ("belief_uncertain", "uint"),
            ("belief_passed", "uint"),
            ("dropped", "uint"),
            ("checked", "uint"),
            ("violations", "uint"),
            ("unchecked", "uint"),
            ("messages_per_s", "uint"),
            ("invalid", "uint"),
            ("worst_margin_mm", "nullable"),
        ],
        "frame" => &[
            ("t", "positive"),
            ("truth", "truths"),
            ("twins", "twins"),
            ("views", "views"),
            ("metrics", "metrics"),
            ("violations", "violations"),
        ],
        "hello" => &[
            ("models", "models"),
            ("robots", "robots"),
            ("cells", "cells"),
            ("rate_hz", "rate"),
            ("max_delay_ms", "positive"),
        ],
        _ => return false,
    };
    value.is_object()
        && !fields.iter().any(|(field, kind)| {
            if *kind == "optional_positive" {
                return value.get(field).is_some_and(|v| !valid(v, "positive"));
            }
            value.get(field).is_none_or(|v| !valid(v, kind))
        })
        && match kind {
            "hello" => {
                if value
                    .get("claim_check")
                    .is_some_and(|v| v != "golf_displacement")
                {
                    return false;
                }
                let robots = value["robots"].as_array().into_iter().flatten();
                let ids = robots
                    .clone()
                    .map(|r| &r["id"])
                    .collect::<std::collections::HashSet<_>>();
                ids.len() == robots.clone().count()
                    && robots.clone().all(|r| {
                        r["model"]
                            .as_str()
                            .is_some_and(|name| value["models"].get(name).is_some())
                    })
            }
            "neighbor" => {
                let age = value.get("envelope_age_ms").unwrap_or(&value["age_ms"]);
                valid(age, "nullable") && (value["bounded"] != true || valid(age, "positive"))
            }
            _ => true,
        }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn round_trip_and_decimation_preserve_served_frames() {
        let fixture: Value =
            serde_json::from_str(include_str!("recording-fixture.json")).expect("valid fixture");
        let hello = json!({"hello": fixture["hello"]}).to_string();
        for (hz, times) in [(20, vec![0., 0.05, 0.1, 0.15]), (10, vec![0., 0.1])] {
            let mut recorder = Recorder::new(Vec::new(), &hello, hz).expect("valid recorder");
            let served: Vec<_> = (0..4)
                .map(|i| {
                    let mut frame = fixture["frame"].clone();
                    frame["t"] = json!(f64::from(i) / f64::from(FRAME_RATE_HZ));
                    rounded(frame).to_string()
                })
                .collect();
            for (i, frame) in served.iter().enumerate() {
                recorder
                    .frame(i as u64 * 50_000_000, frame)
                    .expect("write frame");
            }
            let bytes = recorder.finish().expect("finish gzip");
            let replay = Recording::read(bytes.as_slice()).expect("read gzip");
            assert_eq!(replay.hello, hello);
            assert_eq!(replay.frames.iter().map(|f| f.0).collect::<Vec<_>>(), times);
            for (t, frame) in &replay.frames {
                assert_eq!(frame, &served[(t * 20.).round() as usize]);
            }
            assert_eq!(replay.frame_at(0.), 0);
            assert_eq!(replay.frame_at(0.1), if hz == 20 { 2 } else { 1 });
            assert_eq!(replay.frame_at(0.2), 0);
        }
    }

    #[test]
    fn malformed_nested_recordings_report_the_frame() {
        let fixture: Value =
            serde_json::from_str(include_str!("recording-fixture.json")).expect("valid fixture");
        let hello = json!({"hello": fixture["hello"]}).to_string();
        let paths = [
            "/truth/0/pose/x",
            "/truth/0/joints",
            "/truth/0/members",
            "/twins/0/capsules/0/a",
            "/twins/0/capsules/0/radius",
            "/views/0/viewer",
            "/views/0/neighbors",
            "/views/0/neighbors/0/age_ms",
            "/views/0/neighbors/0/bounded",
            "/metrics/checked",
            "/violations/0/last_t",
        ];
        paths.iter().for_each(|path| {
            let mut frame = fixture["frame"].clone();
            *frame.pointer_mut(path).expect("fixture field") = Value::Null;
            let mut recorder =
                Recorder::new(Vec::new(), &hello, FRAME_RATE_HZ).expect("valid recorder");
            recorder
                .frame(0, &fixture["frame"].to_string())
                .expect("write first frame");
            recorder
                .frame(NANOSECONDS_PER_SECOND, &frame.to_string())
                .expect("write bad frame");
            let bytes = recorder.finish().expect("finish gzip");
            assert!(
                matches!(
                    Recording::read(bytes.as_slice()),
                    Err(RecordingError::Frame { index: 2, .. })
                ),
                "{path}"
            );
        });
        let mut recorder = Recorder::new(Vec::new(), r#"{"hello":{"robots":[]}}"#, FRAME_RATE_HZ)
            .expect("valid recorder");
        recorder
            .frame(0, &fixture["frame"].to_string())
            .expect("write frame");
        let bytes = recorder.finish().expect("finish gzip");
        assert!(matches!(
            Recording::read(bytes.as_slice()),
            Err(RecordingError::Invalid("missing scene"))
        ));
    }

    #[test]
    fn decimation_stays_on_beats_after_late_frames() {
        let mut writer = Recorder::new(Vec::new(), "{}", 10).expect("valid rate");
        let retained = [
            0,
            99_999_999,
            100_000_001,
            150_000_000,
            350_000_000,
            399_999_999,
            400_000_000,
        ]
        .into_iter()
        .map(|t| writer.frame(t, "{}").expect("write frame"))
        .collect::<Vec<_>>();
        assert_eq!(retained, [true, false, true, false, true, false, true]);
    }

    #[test]
    fn single_frame_repeats_with_a_nonzero_period() {
        let recording = Recording {
            hello: "{}".to_owned(),
            frames: vec![(12., "{}".to_owned())],
        };
        assert_eq!(recording.duration(), 0.05);
        assert_eq!(recording.frame_at(0.), 0);
        assert_eq!(recording.frame_at(12.), 0);
    }

    #[test]
    fn rounding_keeps_counts_and_uses_display_units() {
        assert_eq!(
            rounded(json!({"a": [1.23456, -1.23456, 0.0005], "radius": 0.12345,
            "age_ms": 12.36, "gap_mm": -4.26, "t": 12.34567, "checked": 123456789,
            "worst_margin_mm": -0.00012636041729940928})),
            json!({"a": [1.235, -1.235, 0.001], "radius": 0.123,
                "age_ms": 12.4, "gap_mm": -4.3, "t": 12.3457, "checked": 123456789,
                "worst_margin_mm": -0.00012636041729940928})
        );
    }
}
