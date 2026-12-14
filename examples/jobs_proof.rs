//! Deterministic jobs acceptance, using real controllers and delayed twin answers.
use std::path::Path;

use fore::bounds::Shape;
use fore::bridge::scene::Scene;
use fore::bridge::sim::Simulation;
use fore::bridge::world::World;
use fore::wire::BoxPhase;
use fore::wire::Model;
const PAIRS: [(u32, u32); 12] = [
    (1, 2),
    (1, 10),
    (2, 1),
    (2, 10),
    (3, 4),
    (3, 10),
    (4, 3),
    (4, 10),
    (10, 1),
    (10, 2),
    (10, 3),
    (10, 4),
];
fn require_coverage(world: &World, now: u64, views: u64, checks: u64) -> anyhow::Result<()> {
    for pair in PAIRS {
        let c = world
            .coverage()
            .get(&pair)
            .ok_or_else(|| anyhow::anyhow!("missing {pair:?}"))?;
        anyhow::ensure!(
            c.views >= views
                && c.checks >= checks
                && now.saturating_sub(c.last_view_ns) <= 100_000_000,
            "insufficient {pair:?}: {c:?}"
        );
    }
    Ok(())
}

fn scene() -> anyhow::Result<Scene> {
    Ok(Scene::with_models(vec![
        Shape::load_urdf_with_sizes(
            Model::RebotArm,
            Path::new(fore::bounds::ARM_URDF_PATH),
            &fore::model::JOBS_ARM,
        )?,
        Shape::load_urdf(Model::Rpo, Path::new(fore::bounds::HUMANOID_URDF_PATH))?,
    ])?)
}

fn expected_handoffs() -> [(u32, BoxPhase, u8); 12] {
    use BoxPhase::*;
    [
        (1, HeldArm, 0),
        (1, Transfer, 0),
        (2, Falling, 0),
        (2, Tray, 0),
        (10, HeldHuman, 0),
        (10, Pick, 1),
        (3, HeldArm, 1),
        (3, Transfer, 1),
        (4, Falling, 1),
        (4, Tray, 1),
        (10, HeldHuman, 1),
        (10, Pick, 0),
    ]
}

fn main() -> anyhow::Result<()> {
    let scene = scene()?;
    let mut sim = Simulation::jobs(scene.clone(), 1)?;
    let mut world = World::new(scene.clone(), 0, false);
    let mut previous = None;
    let mut last_phase = None;
    let mut cycle = 0;
    let mut started = 0.;
    let mut hands = Vec::new();
    let mut held = [0u64; 5];
    let mut longest = [0u64; 5];
    let mut totals = [0u64; 5];
    let mut reasons = std::collections::BTreeMap::new();
    let mut ages = (u64::MAX, 0u64);
    let mut max_step = 0f64;
    let mut gaps = [f32::INFINITY; 4];
    println!(
        "cycle seconds handoffs_at_s longest_zero_s total_zero_s min_arm_human_gap_m claims beliefs"
    );
    for tick in 0..60000u64 {
        let now = tick * 10_000_000;
        let seconds = now as f64 / 1e9;
        sim.advance(now, |e, at| {
            if let fore::bridge::Event::View { viewer, entries } = &e {
                for entry in entries {
                    if *viewer != 10 {
                        assert!(
                            entry.robot == 10 || (entry.robot - 1) / 2 == (*viewer - 1) / 2,
                            "cross-cell arm state"
                        );
                    }
                    if entry.age_ns != fore::wire::AGE_UNBOUNDED {
                        ages.0 = ages.0.min(entry.age_ns);
                        ages.1 = ages.1.max(entry.age_ns);
                    }
                }
            }
            world.apply(e, at)
        })?;
        if now >= 1_000_000_000 {
            require_coverage(&world, now, 1, 1)?;
        }
        let obs = sim.controllers();
        let answers = sim.answers();
        for (i, (id, _, speed)) in obs.iter().enumerate() {
            held[i] = if *speed == 0. { held[i] + 1 } else { 0 };
            longest[i] = longest[i].max(held[i]);
            anyhow::ensure!(
                held[i] <= 1500,
                "robot {id} held more than 15 seconds at {seconds}; phase={last_phase:?}; answers={answers:?}; robots={:?}",
                obs.iter()
                    .map(|(id, m, s)| (*id, m.pose(), m.joints(), s))
                    .collect::<Vec<_>>()
            );
            totals[i] += u64::from(*speed == 0.);
            if *speed == 0. {
                let why = answers.iter().find(|(r, _)| r == id).unwrap().1;
                let neighbour = if tick < 10 {
                    0
                } else {
                    match why {
                        fore::local::Answer::Measured { neighbour, .. }
                        | fore::local::Answer::Untrusted { neighbour } => neighbour,
                        _ => 0,
                    }
                };
                *reasons.entry((*id, neighbour)).or_insert(0u64) += 1;
            }
        }
        {
            let (_, h, _) = obs.iter().find(|(id, _, _)| *id == 10).unwrap();
            let hp = scene
                .geometry(Model::Rpo)
                .unwrap()
                .positioned(h.pose(), h.joints())?;
            for (i, (_, a, _)) in obs.iter().take(4).enumerate() {
                let ap = scene
                    .geometry(Model::RebotArm)
                    .unwrap()
                    .positioned(a.pose(), a.joints())?;
                if let Some(g) = ap.gap(&hp, 0.) {
                    gaps[i] = gaps[i].min(g);
                }
            }
        }
        let frame = world.frame(now);
        if let Some(e) = frame.box_event {
            if let Some(old) = previous {
                max_step = max_step.max(fore::jobs::distance(e.position, old));
                anyhow::ensure!(
                    fore::jobs::distance(e.position, old) < 0.04,
                    "box discontinuity at {seconds}: {old:?} -> {:?}",
                    e.position
                );
            }
            previous = Some(e.position);
            let phase = (e.owner, e.phase, e.cell);
            if last_phase != Some(phase) {
                if phase != (1, BoxPhase::Pick, 0) {
                    anyhow::ensure!(
                        expected_handoffs().get(hands.len()) == Some(&phase),
                        "missing or out-of-order handoff at {seconds}: {phase:?}"
                    );
                    hands.push((seconds - started, phase));
                }
                last_phase = Some(phase);
                if e.owner == 10 && e.phase == BoxPhase::Pick && e.cell == 0 {
                    cycle += 1;
                    let handoffs = hands
                        .iter()
                        .map(|(at, (owner, phase, cell))| {
                            format!("{owner}:{phase:?}:{cell}@{at:.2}")
                        })
                        .collect::<Vec<_>>()
                        .join(" ");
                    println!(
                        "{cycle} {:.2} [{handoffs}] {:?} {:?} {:?} {} {}",
                        seconds - started,
                        longest.map(|t| t as f64 / 100.),
                        totals.map(|t| t as f64 / 100.),
                        gaps,
                        frame.metrics.violations,
                        frame.metrics.belief_violations
                    );
                    println!("holds by (robot, neighbour): {reasons:?} ticks");
                    anyhow::ensure!(longest.iter().all(|t| *t <= 1500), "deadlock");
                    anyhow::ensure!(
                        frame.metrics.violations == 0
                            && frame.metrics.belief_violations == 0
                            && frame.metrics.invalid == 0
                            && frame.metrics.unchecked == 0,
                        "claim check failed"
                    );
                    require_coverage(&world, now, 100, 1000)?;
                    anyhow::ensure!(
                        hands.len() == 12 && gaps.iter().all(|g| g.is_finite() && *g > 0.),
                        "missing handoff or overlapping robots"
                    );
                    if cycle == 3 {
                        println!("pair observer/neighbour views link_checks");
                        for pair in PAIRS {
                            let c = &world.coverage()[&pair];
                            println!("{pair:?} {} {}", c.views, c.checks);
                        }
                        println!(
                            "PASS: 3 cycles; all handoffs; max box step={max_step:.6} m/10 ms; ages={:.3}..{:.3} ms; checked={}; invalid={}; unchecked={}",
                            ages.0 as f64 / 1e6,
                            ages.1 as f64 / 1e6,
                            frame.metrics.checked,
                            frame.metrics.invalid,
                            frame.metrics.unchecked
                        );
                        return Ok(());
                    }
                    started = seconds;
                    hands.clear();
                    longest = [0; 5];
                    totals = [0; 5];
                    gaps = [f32::INFINITY; 4];
                    reasons.clear();
                }
            }
        }
    }
    anyhow::bail!("did not complete three cycles in 600 simulated seconds")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_views_and_missing_pair_fail_acceptance() -> anyhow::Result<()> {
        let scene = scene()?;
        let mut sim = Simulation::jobs(scene.clone(), 1)?;
        let mut complete = World::new(scene.clone(), 0, false);
        let mut missing = World::new(scene.clone(), 0, false);
        let mut empty = World::new(scene, 0, false);
        for now in (0..=2_000_000_000).step_by(10_000_000) {
            sim.advance(now, |event, at| {
                complete.apply(event.clone(), at);
                if !matches!(event, fore::bridge::Event::View { .. }) {
                    empty.apply(event.clone(), at);
                }
                let mut event = event;
                if let fore::bridge::Event::View { viewer: 1, entries } = &mut event {
                    entries.retain(|e| e.robot != 10);
                }
                missing.apply(event, at);
            })?;
        }
        require_coverage(&complete, 2_000_000_000, 1, 1)?;
        assert!(require_coverage(&missing, 2_000_000_000, 1, 1).is_err());
        assert!(require_coverage(&empty, 2_000_000_000, 1, 1).is_err());
        assert!(require_coverage(&complete, 2_200_000_000, 1, 1).is_err());
        Ok(())
    }
}
