//! Full publisher capacity, including the first physical writes to the reserved queues.
use std::sync::Mutex;
use std::time::Instant;

use fore::bounds::Shape;
use fore::twin::Heard;
use fore::twin::MAX_HOLD_MS;
use fore::twin::MAX_NEIGHBOURS;
use fore::twin::MAX_WAITING;
use fore::twin::Neighbours;
use fore::twin::Received;
use fore::wire::Model;
use fore::wire::Pose;

const PASSES: usize = 2;
const FIRST_PUBLISHER: u32 = 2;

fn main() -> anyhow::Result<()> {
    let mut table = Neighbours::new(1);
    table.set_hold(MAX_HOLD_MS);
    let table = Mutex::new(table);
    let shape = Shape::load_urdf(
        Model::RebotArm,
        std::path::Path::new(fore::bounds::ARM_URDF_PATH),
    )?;
    let geometry = std::sync::Arc::new(shape.positioned(
        Pose {
            x: 0.,
            y: 0.,
            yaw: 0.,
        },
        &vec![0.; shape.tree().joint_count()],
    )?);
    for pass in 0..PASSES {
        let mut times = Vec::with_capacity(MAX_NEIGHBOURS * MAX_WAITING);
        for robot in FIRST_PUBLISHER..FIRST_PUBLISHER + MAX_NEIGHBOURS as u32 {
            for seq in 0..MAX_WAITING as u32 {
                let received = Received {
                    geometry: Some(geometry.clone()),
                    cell: 0,
                    robot,
                    seq,
                    sent_ns: 0,
                    received_ns: 0,
                };
                let mut guard = table
                    .lock()
                    .map_err(|error| anyhow::anyhow!("locking publisher table: {error}"))?;
                let before = Instant::now();
                let result = guard.state(received);
                let elapsed = before.elapsed().as_nanos();
                drop(guard);
                anyhow::ensure!(result == Heard::Kept, "state {robot}/{seq}: {result:?}");
                times.push(elapsed);
            }
        }
        times.sort_unstable();
        let mut guard = table
            .lock()
            .map_err(|error| anyhow::anyhow!("locking publisher table: {error}"))?;
        let before = Instant::now();
        let snapshot = guard.snapshot(u64::try_from(
            std::time::Duration::from_millis(u64::from(MAX_HOLD_MS)).as_nanos(),
        )?);
        let snapshot_ns = before.elapsed().as_nanos();
        drop(guard);
        anyhow::ensure!(times.len() == MAX_NEIGHBOURS * MAX_WAITING);
        anyhow::ensure!(snapshot.seen.len() == MAX_NEIGHBOURS);
        anyhow::ensure!(
            snapshot
                .seen
                .iter()
                .all(|seen| { seen.state == Some(MAX_WAITING as u32 - 1) })
        );
        println!(
            "pass {pass}: {} commits mean_ns {} p99_ns {} max_ns {}; \
             full snapshot_ns {snapshot_ns}, publishers {}",
            times.len(),
            times.iter().sum::<u128>() / times.len() as u128,
            times[times.len() * 99 / 100],
            times[times.len() - 1],
            snapshot.seen.len()
        );
        let mut guard = table
            .lock()
            .map_err(|error| anyhow::anyhow!("locking publisher table for reuse: {error}"))?;
        (FIRST_PUBLISHER..FIRST_PUBLISHER + MAX_NEIGHBOURS as u32).for_each(|robot| {
            guard.leave(robot, 0, MAX_WAITING as u32);
        });
    }
    Ok(())
}
