//! Deterministic loaded-model acceptance check; time advances in 10 ms steps, without sleeps.
//! Run: cargo run --features bridge --example figure8_proof
use std::path::Path;

use anyhow::Context;
use fore::bounds::Shape;
use fore::bridge::scene::Scene;
use fore::bridge::sim::Simulation;
use fore::bridge::world::World;
use fore::wire::Model;

const LAPS: usize = 3;
const ARMS_PER_CELL: usize = 2;
// Allow discovery and clock calibration, then require continuous observation coverage.
const DISCOVERY_NS: u64 = 1_000_000_000;
const MAX_VIEW_GAP_NS: u64 = 100_000_000;
// Each pair must contribute at least 100 views and 1,000 actual per-link checks.
const MIN_VIEWS: u64 = 100;
const MIN_CHECKS: u64 = 1_000;
// Arms hear their cell partner and the humanoid; the humanoid hears all four arms.
const EXPECTED_PAIRS: [(u32, u32); 12] = [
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

fn require_coverage(
    world: &World,
    now: u64,
    minimum_views: u64,
    minimum_checks: u64,
) -> anyhow::Result<()> {
    for pair in EXPECTED_PAIRS {
        let coverage = world
            .coverage()
            .get(&pair)
            .with_context(|| format!("missing observation pair {pair:?}"))?;
        anyhow::ensure!(
            now.saturating_sub(coverage.last_view_ns) <= MAX_VIEW_GAP_NS
                && coverage.views >= minimum_views
                && coverage.checks >= minimum_checks,
            "insufficient coverage for {pair:?}: {coverage:?}; required views={minimum_views}, \
             checks={minimum_checks}, view gap <= {MAX_VIEW_GAP_NS} ns"
        );
    }
    Ok(())
}

const MAX_TICKS: u64 = 40_000;
const TICK_NS: u64 = fore::motion::CONTROL_PERIOD.as_nanos() as u64;
const TICK_S: f64 = TICK_NS as f64 / 1_000_000_000.;
const DEADLOCK_TICKS: u64 = 10_000_000_000 / TICK_NS;
const PASS_EDGE_M: f32 = 0.9;
const CELL_CENTRE_M: f32 = 2.2;
const CENTRE_TOLERANCE_M: f32 = 0.001;
const CELL_A_STOP_S: std::ops::RangeInclusive<f64> = 1.5..=4.;
const RESUME_AFTER_S: std::ops::RangeInclusive<f64> = 2. ..=6.;
const CELL_B_TUCK_BEFORE_S: std::ops::RangeInclusive<f64> = 1. ..=4.;
const CELL_B_MIN_SCALE: f64 = 0.99;

#[derive(Clone, Default)]
struct Pass {
    min: Option<f64>,
    stopped: u64,
    continuous: u64,
    longest: u64,
    passage: Option<f64>,
    claims: u64,
    beliefs: u64,
    deadlocks: u64,
}

fn scene() -> anyhow::Result<Scene> {
    Ok(Scene::with_models(vec![
        Shape::load_urdf(
            Model::RebotArm,
            Path::new("models/rebot_arm/urdf/ReBot_Arm_DM.urdf"),
        )?,
        Shape::load_urdf(Model::Rpo, Path::new("models/rpo/urdf/rpo.urdf"))?,
    ])?)
}

fn run(seed: u64, stress: bool) -> anyhow::Result<()> {
    let scene = scene()?;
    let mut sim = Simulation::demo(scene.clone(), seed, None)?;
    if stress {
        sim.enable_qnx_jitter();
    }
    let mut world = World::new(scene, 0, false);
    let mut transitions: [Vec<(f64, bool)>; 4] = std::array::from_fn(|_| Vec::new());
    let mut completions: [Vec<f64>; 4] = std::array::from_fn(|_| Vec::new());
    let mut last_tuck = [false; 4];
    let mut last_done = [false; 4];
    let mut passes: [[Pass; 2]; LAPS] =
        std::array::from_fn(|_| std::array::from_fn(|_| Pass::default()));
    let mut isolated_views = 0_u64;
    let mut age_range = (u64::MAX, 0_u64);
    let mut lap = 0;
    let mut lap_ends = vec![0.];
    let mut held = [0_u64; 5];
    let mut longest = [0_u64; 5];
    let mut active_pass: Option<(usize, usize)> = None;
    let mut baseline = (0, 0);
    let mut deadlocks = 0;
    for tick in 0..MAX_TICKS {
        let now = tick * TICK_NS;
        let seconds = fore::motion::seconds(now);
        sim.advance(now, |event, at| {
            if let fore::bridge::Event::View { viewer, entries } = &event {
                if (1..=4).contains(viewer) {
                    isolated_views += 1;
                    for entry in entries {
                        assert!(
                            entry.robot == 10 || (entry.robot - 1) / 2 == (*viewer - 1) / 2,
                            "arm {viewer} holds cross-cell arm {} at {at}",
                            entry.robot
                        );
                    }
                }
                for entry in entries {
                    if entry.age_ns != fore::wire::AGE_UNBOUNDED {
                        age_range.0 = age_range.0.min(entry.age_ns);
                        age_range.1 = age_range.1.max(entry.age_ns);
                    }
                }
            }
            world.apply(event, at);
        })?;
        if now >= DISCOVERY_NS {
            require_coverage(&world, now, 1, 1)?;
        }
        let obs = sim.controllers();
        let (_, human, speed) = obs
            .iter()
            .find(|(id, _, _)| *id == 10)
            .context("simulation is missing humanoid controller 10")?;
        let pose = human.pose();
        // A pass includes the outward approach, gap, and upper return as far as |x|=0.9 m.
        // Initial discovery at the crossing is excluded; deadlock checks cover the entire run.
        let current_pass = (pose.x.abs() >= PASS_EDGE_M).then_some((lap, usize::from(pose.x > 0.)));
        if current_pass != active_pass {
            let metrics = world.frame(now).metrics;
            if let Some((lap, cell)) = active_pass {
                passes[lap][cell].claims = metrics.violations - baseline.0;
                passes[lap][cell].beliefs = metrics.belief_violations - baseline.1;
            }
            baseline = (metrics.violations, metrics.belief_violations);
            active_pass = current_pass;
        }
        if let Some((_, cell)) = current_pass {
            let pass = &mut passes[lap][cell];
            pass.min = Some(pass.min.unwrap_or(1.).min(*speed));
            pass.stopped += u64::from(*speed == 0.);
            pass.continuous = if *speed == 0. { pass.continuous + 1 } else { 0 };
            pass.longest = pass.longest.max(pass.continuous);
            if (pose.x.abs() - CELL_CENTRE_M).abs() < CENTRE_TOLERANCE_M
                && pose.y >= 0.
                && pass.passage.is_none()
            {
                pass.passage = Some(seconds);
            }
        }
        for (i, (id, motion, scale)) in obs.iter().enumerate() {
            held[i] = if *scale == 0. { held[i] + 1 } else { 0 };
            longest[i] = longest[i].max(held[i]);
            if held[i] == DEADLOCK_TICKS + 1 {
                deadlocks += 1;
                if let Some((lap, cell)) = current_pass {
                    passes[lap][cell].deadlocks += 1;
                }
            }
            if *id != 10 {
                if last_tuck[i] != motion.tucking() {
                    transitions[i].push((seconds, motion.tucking()));
                    last_tuck[i] = motion.tucking();
                }
                if !last_done[i] && motion.tucked() {
                    completions[i].push(seconds);
                }
                last_done[i] = motion.tucked();
            }
        }
        if human.laps() > lap as u32 {
            lap_ends.push(seconds);
            lap += 1;
            if lap == LAPS {
                let metrics = world.frame(now).metrics;
                println!(concat!(
                    "lap cell lap_s min_scale stopped_s longest_s passage_s ",
                    "arm:start/done/resume_relative_s:tucks deadlocks claims beliefs"
                ));
                let mut targets_met = true;
                for (index, cells) in passes.iter().enumerate() {
                    for (cell, pass) in cells.iter().enumerate() {
                        let passage = pass.passage.with_context(|| {
                            format!("lap {} cell {cell}: never crossed the gap", index + 1)
                        })?;
                        let min = pass.min.with_context(|| {
                            format!("lap {} cell {cell}: never entered pass window", index + 1)
                        })?;
                        let stopped = pass.stopped as f64 * TICK_S;
                        print!(
                            "{} {} {:.2} {:.3} {:.2} {:.2} {:.2}",
                            index + 1,
                            ['A', 'B'][cell],
                            lap_ends[index + 1] - lap_ends[index],
                            min,
                            stopped,
                            pass.longest as f64 * TICK_S,
                            passage
                        );
                        for arm in cell * ARMS_PER_CELL..(cell + 1) * ARMS_PER_CELL {
                            let tucks = transitions[arm]
                                .iter()
                                .filter(|(at, tucked)| {
                                    *tucked && *at >= lap_ends[index] && *at < lap_ends[index + 1]
                                })
                                .count();
                            let start = transitions[arm]
                                .iter()
                                .rev()
                                .find(|(at, tucked)| *tucked && *at <= passage)
                                .with_context(|| {
                                    format!(
                                        "arm {} lap {}: no tuck before passage",
                                        arm + 1,
                                        index + 1
                                    )
                                })?
                                .0;
                            let done = *completions[arm]
                                .iter()
                                .find(|at| **at >= start)
                                .with_context(|| {
                                    format!(
                                        "arm {} lap {}: tuck never completed",
                                        arm + 1,
                                        index + 1
                                    )
                                })?;
                            let end = transitions[arm]
                                .iter()
                                .find(|(at, tucked)| !*tucked && *at > passage)
                                .with_context(|| {
                                    format!(
                                        "arm {} lap {}: no resume after passage",
                                        arm + 1,
                                        index + 1
                                    )
                                })?
                                .0;
                            print!(
                                " {}:{:+.2}/{:+.2}/{:+.2}:{tucks}",
                                arm + 1,
                                start - passage,
                                done - passage,
                                end - passage
                            );
                            targets_met &= tucks == 1 && RESUME_AFTER_S.contains(&(end - passage));
                            if cell == 1 {
                                targets_met &= CELL_B_TUCK_BEFORE_S.contains(&(passage - done));
                            }
                        }
                        println!(" {} {} {}", pass.deadlocks, pass.claims, pass.beliefs);
                        targets_met &= if cell == 0 {
                            min == 0. && CELL_A_STOP_S.contains(&(pass.longest as f64 * TICK_S))
                        } else {
                            min >= CELL_B_MIN_SCALE
                        };
                    }
                }
                println!(
                    "longest continuous speed-zero holds (ids 1,2,3,4,10): {:?} s",
                    longest.map(|ticks| ticks as f64 * TICK_S)
                );
                println!(
                    concat!(
                        "deadlocks={} claim checks={} violations={} ",
                        "belief_violations={} invalid={} unchecked={} "
                    ),
                    deadlocks,
                    metrics.checked,
                    metrics.violations,
                    metrics.belief_violations,
                    metrics.invalid,
                    metrics.unchecked
                );
                println!(
                    "cap passed={} uncertain={}; belief passed={} uncertain={}",
                    metrics.cap_passed,
                    metrics.cap_uncertain,
                    metrics.belief_passed,
                    metrics.belief_uncertain
                );
                println!("observer neighbour views link_checks");
                for (observer, neighbour) in EXPECTED_PAIRS {
                    let coverage = world
                        .coverage()
                        .get(&(observer, neighbour))
                        .context("expected pair missing from final coverage")?;
                    println!(
                        "{observer} {neighbour} {} {}",
                        coverage.views, coverage.checks
                    );
                }
                require_coverage(&world, now, MIN_VIEWS, MIN_CHECKS)?;
                anyhow::ensure!(
                    deadlocks == 0
                        && metrics.violations == 0
                        && metrics.belief_violations == 0
                        && metrics.invalid == 0
                        && metrics.unchecked == 0,
                    "claim check failed"
                );
                println!(
                    "bounded view ages: {:.2}–{:.2} ms",
                    age_range.0 as f64 / 1e6,
                    age_range.1 as f64 / 1e6
                );
                println!("arm views checked={isolated_views}; cross-cell arm states=0");
                anyhow::ensure!(stress || targets_met, "timing or tuck-count target missed");
                println!(
                    "SEED {seed} cycles=3 longest_hold={:.2} deadlocks={deadlocks} violations={} beliefs={} coverage=12/12",
                    *longest.iter().max().unwrap() as f64 * TICK_S,
                    metrics.violations,
                    metrics.belief_violations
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
    }
    anyhow::bail!("did not complete three laps in 400 simulated seconds")
}

#[cfg(test)]
mod tests {
    use fore::bridge::Event;

    use super::*;

    #[test]
    fn withheld_observations_fail_acceptance() -> anyhow::Result<()> {
        let scene = scene()?;
        let mut sim = Simulation::demo(scene.clone(), 1, None)?;
        let mut complete = World::new(scene.clone(), 0, false);
        let mut no_views = World::new(scene.clone(), 0, false);
        let mut missing_pair = World::new(scene, 0, false);
        let end = 4_000_000_000;
        for now in (0..=end).step_by(TICK_NS as usize) {
            sim.advance(now, |event, at| {
                complete.apply(event.clone(), at);
                if !matches!(event, Event::View { .. }) {
                    no_views.apply(event.clone(), at);
                }
                let mut filtered = event;
                if let Event::View { viewer: 1, entries } = &mut filtered {
                    entries.retain(|entry| entry.robot != 10);
                }
                missing_pair.apply(filtered, at);
            })?;
            if now >= DISCOVERY_NS {
                require_coverage(&complete, now, 1, 1)?;
                assert!(require_coverage(&no_views, now, 1, 1).is_err());
                assert!(require_coverage(&missing_pair, now, 1, 1).is_err());
            }
        }
        require_coverage(&complete, end, MIN_VIEWS, MIN_CHECKS)?;
        assert_eq!(no_views.frame(end).metrics.checked, 0);
        assert!(require_coverage(&no_views, end, MIN_VIEWS, MIN_CHECKS).is_err());
        assert!(require_coverage(&missing_pair, end, MIN_VIEWS, MIN_CHECKS).is_err());
        assert!(require_coverage(&complete, end, u64::MAX, MIN_CHECKS).is_err());
        assert!(require_coverage(&complete, end, MIN_VIEWS, u64::MAX).is_err());
        assert!(require_coverage(&complete, end + MAX_VIEW_GAP_NS + 1, 1, 1).is_err());
        assert_eq!(
            complete
                .coverage()
                .values()
                .map(|pair| pair.checks)
                .sum::<u64>(),
            complete.frame(end).metrics.checked
        );
        Ok(())
    }
}

fn main() -> anyhow::Result<()> {
    let seeds: u64 = std::env::args()
        .nth(1)
        .map(|s| s.parse())
        .transpose()?
        .unwrap_or(5);
    anyhow::ensure!(seeds > 0, "need at least one seed");
    let first: u64 = std::env::args()
        .nth(2)
        .map(|s| s.parse())
        .transpose()?
        .unwrap_or(1);
    let end = first.checked_add(seeds).context("seed range overflow")?;
    if first == 1 {
        run(1, false)?;
    }
    for seed in first..end {
        run(seed, true)?;
    }
    Ok(())
}
