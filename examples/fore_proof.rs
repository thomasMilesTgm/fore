//! Golf acceptance: delayed delivery, real geometry, controller portions and independent claims.
use fore::bridge::fore_sim::ForeSimulation;
use fore::bridge::scene::Scene;
use fore::bridge::world::World;
use fore::wire::Model;
fn run(scene: &Scene, seed: u64, deaf: bool) -> anyhow::Result<String> {
    let mut world = World::new(scene.clone(), 0, false);
    let mut sim = ForeSimulation::new(scene.clone(), seed, deaf);
    let name = format!("fore-proof-{}-{seed}-{deaf}", std::process::id());
    let mut server = fore::local::Server::bind(&name)?;
    let mut client = fore::local::Client::connect(&name, fore::local::QUERY_TIMEOUT)?;
    let (send, receive) = std::sync::mpsc::channel::<fore::twin::Snapshot>();
    let target = scene.geometry(Model::Target).expect("target").clone();
    let serving = std::thread::spawn(move || -> anyhow::Result<()> {
        while let Ok(snapshot) = receive.recv() {
            server.serve_ready_one(|request, _| {
                let ready = snapshot.seen.len() == 2;
                let answer = if ready {
                    request.projected_clearance_in_environment(
                        22,
                        &target,
                        &snapshot,
                        Some(0.),
                        &mut fore::twin::ProjectedWork::default(),
                    )
                } else {
                    fore::local::Answer::Untrusted { neighbour: 20 }
                };
                (answer, ready)
            })?;
        }
        Ok(())
    });
    sim.query_with(move |request, snapshot| {
        send.send(snapshot)?;
        let reply = client.query(request)?;
        Ok((reply.answer, reply.ready))
    });
    let ball_shape = scene.geometry(Model::GolfBall).expect("ball");
    let mut previous_ball: Option<(u64, fore::ballistic::Sample)> = None;
    let mut ball_checks = 0;
    let mut escaped = false;
    let mut sampled_miss = f64::INFINITY;
    for now in (0..=600).map(|i| i * 10_000_000) {
        sim.advance(now, |event, at| {
            if let fore::bridge::Event::Truth {
                robot: 21,
                sent_ns,
                state,
            } = &event
                && let Some(actual) = state.ballistic
            {
                if let Some((sampled, held)) = previous_ball {
                    let age = (*sent_ns - sampled) as f64 / 1e9;
                    let sphere = held.sphere(age, age).expect("bounded previous sample");
                    let distance = actual
                        .position
                        .iter()
                        .zip(sphere.centre)
                        .map(|(p, c)| (f64::from(*p) - c).powi(2))
                        .sum::<f64>()
                        .sqrt();
                    escaped |= distance + fore::ballistic::RADIUS > sphere.radius;
                    ball_checks += 1;
                }
                previous_ball = Some((*sent_ns, actual));
                assert!(ball_shape.positioned_state(state).is_ok());
            }
            world.apply(event, at);
        })?;
        // Report the sampled physical distance; permission queries cover continuous portions.
        sampled_miss = sampled_miss.min(sim.report.miss);
    }
    let r = &sim.report;
    anyhow::ensure!(r.struck.is_some(), "seed {seed}: no club strike");
    anyhow::ensure!(
        !escaped && ball_checks == 600,
        "seed {seed}: ball escaped its cone"
    );
    let metrics = world.frame(fore::fore_scene::DURATION_NS).metrics;
    anyhow::ensure!(
        metrics.violations == 0 && metrics.belief_violations == 0 && metrics.invalid == 0,
        "seed {seed}: {metrics:?}"
    );
    for viewer in 20..=22 {
        for neighbour in 20..=22 {
            if viewer == neighbour || (deaf && viewer == 22 && neighbour == 21) {
                continue;
            }
            let c = world
                .coverage()
                .get(&(viewer, neighbour))
                .expect("pair covered");
            anyhow::ensure!(
                c.views > 150 && c.checks > 300,
                "seed {seed}: incomplete pair {viewer}/{neighbour}: {c:?}"
            );
        }
    }
    anyhow::ensure!(
        r.late == 0 && r.worst <= fore::local::QUERY_TIMEOUT,
        "seed {seed}: query deadline"
    );
    let response = if deaf {
        anyhow::ensure!(
            r.contact.is_some() && r.fallen && r.moved.is_none(),
            "seed {seed}: no deaf contact/fall: {r:?}"
        );
        anyhow::ensure!(
            !world.coverage().contains_key(&(22, 21)),
            "deaf view fabricated"
        );
        "—".to_owned()
    } else {
        anyhow::ensure!(
            r.contact.is_none() && r.miss > 0.,
            "seed {seed}: dodge contact: {r:?}"
        );
        let first = r.first_sample.expect("flight advice");
        let moved = r.moved.expect("dodge starts");
        anyhow::ensure!(
            moved >= first && moved >= r.struck.unwrap() && moved - first <= 100_000_000,
            "seed {seed}: slow or premature dodge: {r:?}"
        );
        format!("{:.0}", (moved - first) as f64 / 1e6)
    };
    anyhow::ensure!(
        r.mesh_miss.is_finite(),
        "seed {seed}: no mesh miss measurement"
    );
    let row = format!(
        "| {seed} | {} | {:.6} | {:.6} | {response} | {} | {} | {} | {:.3} |",
        if deaf { "deaf" } else { "dodge" },
        r.mesh_miss,
        sampled_miss,
        r.contact
            .map_or("—".to_owned(), |t| format!("{:.3}", t as f64 / 1e9)),
        r.fallen,
        r.queries,
        r.worst.as_secs_f64() * 1000.
    );
    drop(sim);
    serving.join().expect("IPC server thread")?;
    Ok(row)
}
fn all() -> anyhow::Result<()> {
    let scene = fore::fore_scene::scene()?;
    println!(
        "| Seed | Take | Mesh miss (m) | Clearance lower bound (m) | Response (ms) | Contact (s) | Fell | Queries | Worst (ms) |"
    );
    println!("|---|---|---:|---:|---:|---:|---|---:|---:|");
    for deaf in [false, true] {
        for seed in 1..=20 {
            println!("{}", run(&scene, seed, deaf)?);
        }
    }
    Ok(())
}
fn main() -> anyhow::Result<()> {
    all()
}
#[cfg(test)]
mod tests {
    #[test]
    fn twenty_seeds_both_takes() {
        super::all().expect("golf acceptance");
    }
}
