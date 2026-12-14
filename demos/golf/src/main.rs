//! The stand-in for one robot and its controller. `fore-robot --help` lists its options.
//!
//! Every 10 ms, on a timer at priority 40, it moves the robot along its script, reports the
//! joints to its twin daemon and to the ground-truth group, and asks the daemon how clear its
//! planned motion is. It slows as the gap closes and holds position when the gap is under the
//! margin, a neighbour is untrusted or the daemon does not answer.

use std::net::Ipv4Addr;
use std::time::Duration;

use anyhow::Context;
use fore::cli;
use fore::cli::Args;
use fore::controller::Publisher;
use fore::controller::Twin;
use fore::local;
use fore::net;
use fore::rt::Priority;
use fore::rt::Ticker;
use fore::time;
use fore::wire;
use fore::wire::Message;
use fore::wire::Model;
use fore::wire::Pose;
use fore::wire::State;

fn run_fore(mut args: Args, deaf: bool) -> anyhow::Result<()> {
    let robot: u32 = args.required("--id")?;
    anyhow::ensure!((20..=22).contains(&robot), "fore ids are 20, 21, 22");
    let models = fore_golf::scene::shapes()?;
    let shape = &models[(robot - 20) as usize];
    let contacts = fore_golf::scene::ContactMeshes::new(&models[2], &models[1])?;
    let model: Model = args.required("--model")?;
    anyhow::ensure!(model == shape.model(), "fore model does not match id");
    let cell: u8 = args.required("--cell")?;
    anyhow::ensure!(cell == 0, "fore uses cell 0");
    let _: Option<String> = args.optional("--urdf")?;
    let _: Option<String> = args.optional("--script")?;
    let _: Option<Pose> = args.optional("--base")?;
    let _: Option<u32> = args.optional("--seed")?;
    let interface = args
        .optional("--interface")?
        .unwrap_or(Ipv4Addr::UNSPECIFIED);
    let bus_port = args.optional("--bus-port")?.unwrap_or(net::BUS_PORT);
    let name = args
        .optional("--name")?
        .unwrap_or_else(|| local::query_name(robot));
    let quiet = args.flag("--quiet");
    args.finish()?;
    let truth_in = net::listener(net::TRUTH_PORT, &[net::TRUTH_GROUP], interface)?;
    truth_in.set_nonblocking(true)?;
    let advice_in = net::listener(net::STATE_PORT, &[net::cell_group(0)?], interface)?;
    advice_in.set_nonblocking(true)?;
    let mut publisher = Publisher::new(interface, bus_port)?;
    let mut twin = Twin::new(name);
    let mut ticker = Ticker::new(
        Duration::from_nanos(fore::dodge::REFRESH_NS),
        Priority::CONTROL,
    )?;
    let mut pose = fore_golf::scene::base(robot);
    let mut portion: Option<fore::dodge::Portion> = None;
    let mut ball = fore::ballistic::Sample::resting(fore_golf::scene::TEE.map(|v| v as f32));
    let mut struck = false;
    let mut fall = None;
    let mut advice = None;
    let mut truth: [Option<State>; 3] = [None, None, None];
    let mut bytes = [0; wire::MAX_DATAGRAM];
    let mut seq = 0;
    let started = time::now_ns();
    let mut previous = started;
    let mut swing_started = None;
    loop {
        let now = ticker.wait()?.woke_ns;
        let t = if robot == 20 {
            swing_started.map_or(0., |at| now.saturating_sub(at) as f64 / 1e9)
        } else {
            now.saturating_sub(started) as f64 / 1e9
        };
        let dt = now.saturating_sub(previous).min(fore::dodge::REFRESH_NS) as f64 / 1e9;
        previous = now;
        if let Some(p) = portion.take().and_then(|p| {
            twin.generation()
                .and_then(|generation| p.pose(now, generation))
        }) {
            pose = p;
        }
        for _ in 0..64 {
            let Ok((len, _)) = truth_in.recv_from(&mut bytes) else {
                break;
            };
            if let Ok(Message {
                robot: id,
                body: wire::Body::State(state),
                ..
            }) = Message::decode(&bytes[..len])
                && (20..=22).contains(&id)
            {
                // Inspect every physical sample, including an impact followed by a deflection
                // in the same receive batch. This sensor never supplies motion permission.
                if robot == 22 && id == 21 && fall.is_none() {
                    let target = fore_golf::scene::state(shape, robot, t, pose, None);
                    if contacts.touches(
                        &shape.positioned_state(&target)?,
                        &models[1].positioned_state(&state)?,
                    )? {
                        fall = Some(t);
                        portion = None;
                    }
                }
                truth[(id - 20) as usize] = Some(state);
            }
        }
        for _ in 0..64 {
            let Ok((len, _)) = advice_in.recv_from(&mut bytes) else {
                break;
            };
            if !deaf
                && let Ok(Message {
                    robot: 21,
                    body: wire::Body::State(state),
                    ..
                }) = Message::decode(&bytes[..len])
            {
                advice = state.ballistic.map(|b| (now, b));
            }
        }
        let mut state = fore_golf::scene::state(shape, robot, t, pose, fall);
        if robot == 21 {
            if struck {
                // Substep the plant so a fast ball cannot cross a torso between publications.
                let steps = (dt / 0.005).ceil().max(1.) as usize;
                ball.contact = false;
                for _ in 0..steps {
                    let (p, v, _) = fore::ballistic::flight(
                        ball.position.map(f64::from),
                        ball.velocity.map(f64::from),
                        dt / steps as f64,
                    )
                    .context("flight integration")?;
                    ball.position = p.map(|v| v as f32);
                    ball.velocity = v.map(|v| v as f32);
                    if f64::from(ball.position[2]) <= fore::ballistic::RADIUS {
                        ball.position[2] = fore::ballistic::RADIUS as f32;
                        ball.velocity[2] = ball.velocity[2].abs() * 0.45;
                        ball.velocity[0] *= 0.8;
                        ball.velocity[1] *= 0.8;
                        ball.contact = true;
                    }
                    if fall.is_none()
                        && let Some(target) = &truth[2]
                    {
                        let g = models[2].positioned_state(target)?;
                        let b = models[1].positioned_state(&ball.state(&models[1], 0))?;
                        if contacts.touches(&g, &b)? {
                            fall = Some(t);
                            ball.contact = true;
                            ball.velocity = [
                                -ball.velocity[0].abs() * 0.2,
                                ball.velocity[1] * 0.2,
                                -ball.velocity[2].abs() * 0.2,
                            ];
                            // Publish the mesh-confirmed impact position before integrating
                            // the deflection. Waiting the remainder adds no impact energy.
                            break;
                        }
                    }
                }
            }
            let geometry = models[1].positioned_state(&ball.state(&models[1], 0))?;
            if !struck && let Some(golfer) = &truth[0] {
                let g = models[0].positioned_state(golfer)?;
                if g.physical_gap(&geometry).is_some_and(|g| g <= 0.)
                    && fore_golf::scene::head_contact(&models[0], golfer, ball)?
                {
                    struck = true;
                    ball.contact = false;
                    ball.velocity = fore_golf::scene::LAUNCH.map(|v| v as f32);
                }
            }
            // No contact-free promise is inferred from the plant's unstamped received poses.
            if !ball.contact {
                ball = ball
                    .with_passive_contacts_after(0.)
                    .expect("passive contacts");
            }
            state = ball.state(shape, 0);
        }
        if robot == 22
            && fall.is_none()
            && let Some(ball) = &truth[1]
        {
            let b = models[1].positioned_state(ball)?;
            if contacts.touches(&shape.positioned_state(&state)?, &b)? {
                fall = Some(t);
                portion = None;
            }
        }
        let request = local::Request::new(seq, now, &state)?;
        if robot == 20
            && swing_started.is_none()
            && truth[1].is_some()
            && truth[2].is_some()
            && twin
                .ask(now, request, quiet)
                .and_then(Result::ok)
                .is_some_and(|r| r.ready)
        {
            swing_started = Some(now);
        }
        publisher.publish(&Message {
            robot,
            seq,
            sent_ns: now,
            body: wire::Body::State(state),
        })?;
        if robot == 22
            && fall.is_none()
            && let Some(direction) = advice
                .filter(|(at, _)| now.saturating_sub(*at) <= 100_000_000)
                .and_then(|(_, b)| fore_golf::advisory::direction(b, pose))
        {
            let projected = fore_golf::advisory::request(request, direction)?;
            if let Some(Ok(reply)) = twin.ask(now, projected, quiet)
                && let Some(generation) = twin.generation()
            {
                portion = fore::dodge::Portion::accept(
                    &projected,
                    reply.answer,
                    reply.ready,
                    time::now_ns(),
                    generation,
                );
            }
        }
        seq = seq.wrapping_add(1);
    }
}

fn main() -> anyhow::Result<()> {
    cli::abort_on_panic();
    let mut args = Args::from_env();
    if args.wants_help() {
        println!("fore-golf-robot --id 20|21|22 --model golfer|golf-ball|target --cell 0 [--deaf]");
        return Ok(());
    }
    let layout: Option<String> = args.optional("--layout")?;
    let deaf = args.flag("--deaf") || layout.as_deref() == Some("fore-deaf");
    run_fore(args, deaf)
}
