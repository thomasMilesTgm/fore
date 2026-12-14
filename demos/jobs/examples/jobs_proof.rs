//! Deterministic jobs acceptance, using real controllers and delayed twin answers.
#[path = "../tests/support/job_environment.rs"]
mod environment_queries;
use std::path::Path;

use anyhow::Context;
use fore::bounds::Shape;
use fore::bridge::scene::Scene;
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
    Ok(fore_jobs::scene::with_models(vec![
        Shape::load_urdf_with_sizes(
            Model::RebotArm,
            Path::new(fore::bounds::ARM_URDF_PATH),
            &fore_jobs::ARM,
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

/// One delivery starts with H lifting from the opposite tray and ends with the
/// receiving arm's actual pick, including A1's pick just beyond a cycle boundary.
#[derive(Default)]
struct Handover {
    cell: u8,
    run: u64,
    longest: u64,
    neighbour: u32,
    placed: Option<f64>,
    arm_held: u64,
}
impl Handover {
    fn stopped(&mut self, answer: fore::local::Answer) -> anyhow::Result<()> {
        let fore::local::Answer::Measured { neighbour, .. } = answer else {
            anyhow::bail!("handover stop has no measured neighbour: {answer:?}");
        };
        anyhow::ensure!(neighbour == 1 + 2 * u32::from(self.cell), "wrong blocker");
        self.run += 1;
        if self.run > self.longest {
            self.longest = self.run;
            self.neighbour = neighbour;
        }
        Ok(())
    }
    fn placed(&mut self, seconds: f64) -> anyhow::Result<()> {
        anyhow::ensure!(
            (150..=400).contains(&self.longest),
            "cell {}: expected H stop 1.5 to 4 s, got {} s",
            self.cell,
            self.longest as f64 / 100.
        );
        self.placed = Some(seconds);
        Ok(())
    }
    fn picked(&self, human_y: f32) -> anyhow::Result<()> {
        anyhow::ensure!(self.placed.is_some(), "pick before placement");

        anyhow::ensure!(
            human_y <= -1.30,
            "picked before H stepped clear: y={human_y}"
        );
        Ok(())
    }
}

fn run(seed: u64) -> anyhow::Result<()> {
    let scene = scene()?;
    let mut sim = fore_jobs::sim::jobs(scene.clone(), seed)?;
    sim.enable_qnx_jitter();
    let mut world = World::new(scene.clone(), 0, false);
    let human_meshes = environment_queries::RobotMeshes::new(
        scene
            .geometry(Model::Rpo)
            .context("missing humanoid geometry")?,
    )?;
    let arm_meshes = environment_queries::RobotMeshes::new(
        scene
            .geometry(Model::RebotArm)
            .context("missing arm geometry")?,
    )?;
    let mut arm_clearance = environment_queries::Clearance::new()?;
    let mut environment_clearance = environment_queries::Clearance::new()?;
    // Seed the measured minimum with both high place stances before checking the routes.
    for cell in 0..2 {
        let shape = scene
            .geometry(Model::Rpo)
            .context("missing humanoid geometry")?;
        let at = shape.positioned(
            fore_jobs::jobs::stance(fore_jobs::jobs::pick(cell)),
            &fore_jobs::jobs::human_joints(shape.tree(), true)?,
        )?;
        environment_clearance.check(
            &human_meshes,
            &at,
            None,
            environment_queries::HUMAN_CLEARANCE_M,
        )?;
    }
    let mut delivery: Option<Handover> = None;
    let mut deliveries = 0;
    let mut stop_min = u64::MAX;
    let mut stop_max = 0;
    let mut arm_min = u64::MAX;
    let mut arm_max = 0;
    let mut previous = None;
    let mut last_phase = None;
    let mut cycle = 0;
    let mut started = 0.;
    let mut hands = Vec::new();
    let mut held = [0u64; 5];
    let mut longest = [0u64; 5];
    let mut run_longest = 0u64;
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
        let mut cross_cell = false;
        sim.advance(now, |e, at| {
            if let fore::bridge::Event::View { viewer, entries } = &e {
                for entry in entries {
                    if *viewer != 10 {
                        cross_cell |=
                            !(entry.robot == 10 || (entry.robot - 1) / 2 == (*viewer - 1) / 2);
                    }
                    if entry.age_ns != fore::wire::AGE_UNBOUNDED {
                        ages.0 = ages.0.min(entry.age_ns);
                        ages.1 = ages.1.max(entry.age_ns);
                    }
                }
            }
            world.apply(e, at)
        })?;
        anyhow::ensure!(!cross_cell, "cross-cell arm state at {seconds}");
        if now >= 1_000_000_000 {
            require_coverage(&world, now, 1, 1)?;
        }
        let obs = sim.controllers();
        let answers = sim.answers();
        for (i, (id, _, speed)) in obs.iter().enumerate() {
            held[i] = if *speed == 0. { held[i] + 1 } else { 0 };
            longest[i] = longest[i].max(held[i]);
            run_longest = run_longest.max(held[i]);
            anyhow::ensure!(
                held[i] <= 1500,
                "robot {id} held more than 15 seconds at {seconds}; phase={last_phase:?}; \
                answers={answers:?}; robots={:?}",
                obs.iter()
                    .map(|(id, m, s)| (*id, m.pose(), m.joints(), s))
                    .collect::<Vec<_>>()
            );
            totals[i] += u64::from(*speed == 0.);
            if *speed == 0. {
                let why = answers
                    .iter()
                    .find(|(r, _)| r == id)
                    .context("missing robot answer")?
                    .1;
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
            let (_, h, _) = obs
                .iter()
                .find(|(id, _, _)| *id == 10)
                .context("missing humanoid controller")?;
            let hp = scene
                .geometry(Model::Rpo)
                .context("missing humanoid geometry")?
                .positioned(h.pose(), h.joints())?;
            environment_clearance
                .check(
                    &human_meshes,
                    &hp,
                    None,
                    environment_queries::HUMAN_CLEARANCE_M,
                )
                .map_err(|e| anyhow::anyhow!("at {seconds:.2}s: {e}"))?;
            for (i, (_, a, _)) in obs.iter().take(4).enumerate() {
                let ap = scene
                    .geometry(Model::RebotArm)
                    .context("missing arm geometry")?
                    .positioned(a.pose(), a.joints())?;
                arm_clearance
                    .check(
                        &arm_meshes,
                        &ap,
                        Some((i / 2) as u8),
                        environment_queries::ARM_CLEARANCE_M,
                    )
                    .map_err(|e| anyhow::anyhow!("arm {} at {seconds:.2}s: {e}", i + 1))?;
                if let Some(g) = ap.gap(&hp, 0.) {
                    gaps[i] = gaps[i].min(g);
                }
            }
        }
        let frame = world.frame(now);
        let (_, human, human_speed) = obs
            .iter()
            .find(|(id, _, _)| *id == 10)
            .context("missing humanoid controller")?;
        if let Some(d) = &mut delivery {
            let arm_id = 1 + 2 * u32::from(d.cell);
            if d.placed.is_none() {
                // Only the incoming approach to this pick spot counts, not the source tray.
                let near = (human.pose().x
                    - fore_jobs::jobs::stance(fore_jobs::jobs::pick(d.cell)).x)
                    .abs()
                    < 0.05
                    && human.pose().y > -1.4;
                if near && *human_speed == 0. {
                    d.stopped(
                        answers
                            .iter()
                            .find(|(id, _)| *id == 10)
                            .context("missing humanoid answer")?
                            .1,
                    )?;
                    anyhow::ensure!(
                        human.pose().y < -1.0,
                        "H stopped on placement stance at {seconds}: {:?}",
                        human.pose()
                    );
                } else {
                    d.run = 0;
                }
            } else {
                let (_, _, speed) = obs
                    .iter()
                    .find(|(id, _, _)| *id == arm_id)
                    .context("missing arm controller")?;
                if *speed == 0.
                    && matches!(
                        answers
                            .iter()
                            .find(|(id, _)| *id == arm_id)
                            .context("missing arm answer")?
                            .1,
                        fore::local::Answer::Measured { neighbour: 10, .. }
                    )
                {
                    d.arm_held += 1;
                }
            }
        }
        if let Some(e) = frame.box_event {
            if let Some(old) = previous {
                max_step = max_step.max(fore_jobs::jobs::distance(e.position, old));
                anyhow::ensure!(
                    fore_jobs::jobs::distance(e.position, old) < 0.04,
                    "box discontinuity at {seconds}: {old:?} -> {:?}",
                    e.position
                );
            }
            previous = Some(e.position);
            let phase = (e.owner, e.phase, e.cell);
            if last_phase != Some(phase) {
                if e.owner == 10 && e.phase == BoxPhase::HeldHuman {
                    anyhow::ensure!(delivery.is_none(), "overlapping deliveries");
                    delivery = Some(Handover {
                        cell: 1 - e.cell,
                        ..Handover::default()
                    });
                }
                if e.owner == 10 && e.phase == BoxPhase::Pick {
                    let d = delivery.as_mut().context("delivery before placement")?;
                    anyhow::ensure!(d.cell == e.cell, "wrong placement cell");
                    d.placed(seconds)?;
                }
                if e.phase == BoxPhase::HeldArm
                    && e.owner % 2 == 1
                    && let Some(d) = delivery.take()
                {
                    anyhow::ensure!(e.cell == d.cell, "wrong picking arm");
                    d.picked(human.pose().y)?;
                    deliveries += 1;
                    stop_min = stop_min.min(d.longest);
                    stop_max = stop_max.max(d.longest);
                    arm_min = arm_min.min(d.arm_held);
                    arm_max = arm_max.max(d.arm_held);
                    println!(
                        "handover cycle={} arm={} H_longest_stop={:.2}s neighbour={} \
                        arm_clearance_held_after_place={:.2}s place_to_pick={:.2}s \
                        pick_at={seconds:.2}s",
                        (deliveries + 1) / 2,
                        e.owner,
                        d.longest as f64 / 100.,
                        d.neighbour,
                        d.arm_held as f64 / 100.,
                        seconds - d.placed.context("pick without placement time")?
                    );
                }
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
                    anyhow::ensure!(seconds - started <= 75., "cycle exceeds 75 s");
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
                    started = seconds;
                    hands.clear();
                    longest = [0; 5];
                    totals = [0; 5];
                    gaps = [f32::INFINITY; 4];
                    reasons.clear();
                }
            }
        }
        if cycle == 3 && deliveries == 6 {
            anyhow::ensure!(
                frame.metrics.violations == 0
                    && frame.metrics.belief_violations == 0
                    && frame.metrics.invalid == 0
                    && frame.metrics.unchecked == 0,
                "final pick claim check failed"
            );
            require_coverage(&world, now, 100, 1000)?;
            println!("pair observer/neighbour views link_checks");
            for pair in PAIRS {
                let c = world
                    .coverage()
                    .get(&pair)
                    .context("missing final pair coverage")?;
                println!("{pair:?} {} {}", c.views, c.checks);
            }
            println!(
                "PASS: 3 cycles; 6 negotiated handovers and their completed picks; all \
                handoffs; max box step={max_step:.6} m/10 ms; ages={:.3}..{:.3} ms; checked={}; \
                invalid={}; unchecked={}",
                ages.0 as f64 / 1e6,
                ages.1 as f64 / 1e6,
                frame.metrics.checked,
                frame.metrics.invalid,
                frame.metrics.unchecked
            );
            println!(
                "human/environment minimum={:.9} m: {}; every 10 ms control step, margin=0.005 m",
                environment_clearance.minimum, environment_clearance.witness
            );
            println!(
                "SEED {seed} cycles=3 longest_hold={:.2} deadlocks=0 violations=0 beliefs=0 \
                coverage=12/12 arm_environment={:.9} handover_min={:.2} handover_max={:.2} arm_hold_min={:.2} arm_hold_max={:.2}",
                run_longest as f64 / 100.,
                arm_clearance.minimum,
                stop_min as f64 / 100.,
                stop_max as f64 / 100.,
                arm_min as f64 / 100.,
                arm_max as f64 / 100.
            );
            println!("QUERY {seed}: {:?}", sim.query_timing());
            anyhow::ensure!(
                sim.query_timing().meets_deadline(),
                "query deadline missed: {:?}",
                sim.query_timing()
            );
            return Ok(());
        }
    }
    anyhow::bail!("did not complete three cycles in 600 simulated seconds")
}

fn main() -> anyhow::Result<()> {
    let seeds: u64 = std::env::args()
        .nth(1)
        .map(|s| s.parse())
        .transpose()?
        .unwrap_or(20);
    anyhow::ensure!(seeds > 0, "need at least one seed");
    let first: u64 = std::env::args()
        .nth(2)
        .map(|s| s.parse())
        .transpose()?
        .unwrap_or(1);
    let end = first
        .checked_add(seeds)
        .context("seed range overflows u64")?;
    for seed in first..end {
        run(seed)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn handover_acceptance_boundaries() -> anyhow::Result<()> {
        for ticks in [150, 400] {
            let mut handover = Handover {
                longest: ticks,
                ..Handover::default()
            };
            handover.placed(1.)?;
            handover.picked(-1.30)?;
            assert!(handover.picked((-1.30_f32).next_up()).is_err());
        }
        for ticks in [0, 149, 401] {
            let mut handover = Handover {
                longest: ticks,
                ..Handover::default()
            };
            assert!(handover.placed(1.).is_err());
        }
        let mut handover = Handover::default();
        assert!(handover.picked(-1.4).is_err());
        assert!(handover.stopped(fore::local::Answer::NoNeighbours).is_err());
        assert!(
            handover
                .stopped(fore::local::Answer::Measured {
                    gap_m: 0.04,
                    neighbour: 3,
                    neighbour_age_ns: 0,
                    retreat_gain_m: 0.,
                    watched_pose: None,
                })
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn three_cycles_clear_the_environment_at_every_control_step() -> anyhow::Result<()> {
        run(1)
    }

    #[test]
    fn missing_views_and_missing_pair_fail_acceptance() -> anyhow::Result<()> {
        let scene = scene()?;
        let mut sim = fore_jobs::sim::jobs(scene.clone(), 1)?;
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
