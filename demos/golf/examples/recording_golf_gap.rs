//! Reconstruct sampled golf mesh gaps from recorded poses, without running a plant or nodes.
use std::io::Read;

use fore::ballistic::Sample;
use fore::wire::Pose;
use fore_golf::scene as fore_scene;
use serde_json::Value;

fn main() -> anyhow::Result<()> {
    let shapes = fore_scene::shapes()?;
    let ball = &shapes[1];
    let target = &shapes[2];
    let meshes = fore_scene::ContactMeshes::new(target, ball)?;
    for path in std::env::args().skip(1) {
        let mut text = String::new();
        flate2::read::GzDecoder::new(std::fs::File::open(&path)?).read_to_string(&mut text)?;
        let mut minimum = (f64::INFINITY, 0.);
        let mut start = None;
        for line in text.lines().skip(1) {
            let frame: Value = serde_json::from_str(line)?;
            let t = frame["t"].as_f64().unwrap();
            let start = *start.get_or_insert(t);
            let truth = frame["truth"].as_array().unwrap();
            let find = |id| truth.iter().find(|r| r["id"] == id);
            let (Some(b), Some(r)) = (find(21), find(22)) else {
                continue;
            };
            let pose = |r: &Value| Pose {
                x: r["pose"]["x"].as_f64().unwrap() as f32,
                y: r["pose"]["y"].as_f64().unwrap() as f32,
                yaw: r["pose"]["yaw"].as_f64().unwrap() as f32,
            };
            let mut bs = fore_scene::state(ball, 21, 0., pose(b), None);
            bs.ballistic = Some(Sample {
                position: ["x", "y", "z"].map(|k| b["pose"][k].as_f64().unwrap() as f32),
                velocity: [0.; 3],
                free_until: 0.,
                contact: false,
            });
            let mut ts = fore_scene::state(target, 22, 0., pose(r), None);
            for (joint, motion) in target.tree().moving_joints() {
                let value = r["joints"][&joint.name].as_f64().unwrap() as f32;
                // JSON rounds radians to three decimals; undo overshoot at the fall limit.
                ts.joints[motion.index] = if joint.name == "fall" {
                    value.min(std::f32::consts::FRAC_PI_2)
                } else {
                    value
                };
            }
            let gap = meshes.gap(&target.positioned_state(&ts)?, &ball.positioned_state(&bs)?)?;
            if gap < minimum.0 {
                minimum = (gap, t - start);
            }
        }
        println!(
            "{path}: sampled mesh gap {:.9} m at {:.3} playback seconds",
            minimum.0, minimum.1
        );
    }
    Ok(())
}
