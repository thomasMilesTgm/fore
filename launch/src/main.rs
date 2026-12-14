use std::collections::BTreeMap;
use std::net::Ipv4Addr;
use std::net::TcpListener;
use std::path::Path;
use std::path::PathBuf;
use std::process::Child;
use std::process::Stdio;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Duration;

use anyhow::Context;
use anyhow::bail;
use anyhow::ensure;
use fore_launch::Command;
use fore_launch::Deployment;
use fore_launch::Manifest;

static STOP: AtomicBool = AtomicBool::new(false);
extern "C" fn stop(_: libc::c_int) {
    STOP.store(true, Ordering::Relaxed);
}
const HELP: &str = "fore-launch <figure8|jobs|golf|arms|five|fore|fore-deaf> <build|push|start|stop|status|logs|viewer>
  --dry-run                 print commands without executing or contacting nodes
  --verbose                 show full commands and command output
  --node NAME=IP            override DHCP MAC lookup (repeatable)
  --key PATH                SSH key (default FORE_SSH_KEY or vms/id_ed25519)
  logs NODE [LINES]          last lines of each log (default 20)
  viewer [--simulate] [--layout NAME] [--deaf] [--replay FILE]
         [--port N] [--ws-port N] [--interface IP] [--fault ID] [--seed N]
         [--record FILE] [--record-hz N] [--verbose]
  QNX_SDP defaults to ~/qnx800; FORE_ROBOT_ARGS adds controller options.
  FORE_LEASES defaults to /var/lib/misc/dnsmasq.leases.
";

struct Children(Vec<Child>);
impl Drop for Children {
    fn drop(&mut self) {
        for child in &mut self.0 {
            if child.try_wait().ok().flatten().is_some() {
                continue;
            }
            // SAFETY: the PID belongs to this owned child; SIGTERM lets recorders finish gzip.
            unsafe {
                libc::kill(child.id() as libc::pid_t, libc::SIGTERM);
            }
        }
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        for child in &mut self.0 {
            while child.try_wait().ok().flatten().is_none() && std::time::Instant::now() < deadline
            {
                std::thread::sleep(Duration::from_millis(20));
            }
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
fn execute(root: &Path, commands: Vec<Command>, dry: bool, verbose: bool) -> anyhow::Result<()> {
    let mut children = Children(Vec::new());
    for command in commands {
        if dry || verbose {
            println!("{}", command.display());
        }
        if dry {
            continue;
        }
        if command.background {
            children.0.push(
                std::process::Command::new(&command.program)
                    .args(&command.args)
                    .current_dir(root)
                    .stdin(Stdio::null())
                    .spawn()
                    .with_context(|| format!("starting {}", command.display()))?,
            );
            continue;
        }
        for attempt in 1..=command.attempts {
            let output = std::process::Command::new(&command.program)
                .args(&command.args)
                .current_dir(root)
                .stdin(Stdio::null())
                .output()
                .with_context(|| format!("running {}", command.display()))?;
            report_output(
                &command,
                &output,
                verbose,
                attempt,
                &mut std::io::stdout(),
                &mut std::io::stderr(),
            )?;
            if output.status.success() {
                break;
            }
            ensure!(
                attempt < command.attempts,
                "{} failed: {}",
                command.display(),
                output.status
            );
            std::thread::sleep(Duration::from_secs(1));
        }
    }
    if !children.0.is_empty() {
        while !STOP.load(Ordering::Relaxed) {
            for child in &mut children.0 {
                if let Some(status) = child.try_wait()? {
                    bail!("viewer process stopped: {status}");
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    Ok(())
}

fn report_output(
    command: &Command,
    output: &std::process::Output,
    verbose: bool,
    attempt: u8,
    stdout: &mut impl std::io::Write,
    stderr: &mut impl std::io::Write,
) -> std::io::Result<()> {
    if !output.status.success() {
        writeln!(stderr, "failed (attempt {attempt}): {}", command.display())?;
    }
    if verbose || command.show_output || !output.status.success() {
        stdout.write_all(&output.stdout)?;
        stderr.write_all(&output.stderr)?;
    }
    if output.status.success() && !command.summary.is_empty() {
        writeln!(stdout, "{}", command.summary)?;
    }
    Ok(())
}

fn viewer(
    root: &Path,
    manifest: &Manifest,
    layout: &str,
    args: &[String],
    dry: bool,
) -> anyhow::Result<Vec<Command>> {
    let env_port = |name: &str, default: u16| -> anyhow::Result<u16> {
        Ok(std::env::var(name)
            .ok()
            .map(|s| s.parse())
            .transpose()?
            .unwrap_or(default))
    };
    let mut port = env_port("FORE_VIEWER_PORT", 8123)?;
    let mut ws = env_port("FORE_BRIDGE_PORT", 8124)?;
    let mut bridge_args = Vec::new();
    let mut replay = String::new();
    let mut quiet = true;
    let mut chosen = layout.to_owned();
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        match flag.as_str() {
            "--verbose" => quiet = false,
            "--simulate" => bridge_args.push(flag.clone()),
            "--deaf" => chosen = "fore-deaf".into(),
            "--port" => port = it.next().context("--port needs a value")?.parse()?,
            "--ws-port" => ws = it.next().context("--ws-port needs a value")?.parse()?,
            "--layout" => chosen = it.next().context("--layout needs a value")?.clone(),
            "--replay" => replay = it.next().context("--replay needs a file")?.clone(),
            "--interface" | "--fault" | "--seed" | "--record" | "--record-hz" => {
                bridge_args.push(flag.clone());
                bridge_args.push(
                    it.next()
                        .with_context(|| format!("{flag} needs a value"))?
                        .clone(),
                );
            }
            _ => bail!("unknown viewer option {flag}"),
        }
    }
    ensure!(
        port != 0 && ws != 0 && port != ws,
        "page and WebSocket need distinct nonzero ports"
    );
    manifest.validate(&chosen)?;
    if !dry {
        drop(
            TcpListener::bind((Ipv4Addr::LOCALHOST, port))
                .context("viewer page port unavailable")?,
        );
        if replay.is_empty() {
            drop(TcpListener::bind((Ipv4Addr::LOCALHOST, ws)).context("bridge port unavailable")?);
        }
    }
    let mut out = Vec::new();
    if replay.is_empty() {
        out.push(Command::new(
            root.join("scripts/fetch-models").display().to_string(),
            vec![],
        ));
        let bridge = if let Ok(path) = std::env::var("FORE_BRIDGE_BIN") {
            PathBuf::from(path)
        } else {
            out.push(Command::new(
                "cargo",
                vec![
                    "build".into(),
                    "--quiet".into(),
                    "-p".into(),
                    manifest.package.clone(),
                    "--features".into(),
                    "bridge".into(),
                    "--bin".into(),
                    manifest.bridge.clone(),
                ],
            ));
            let target = std::env::var("CARGO_TARGET_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|_| root.join("target"));
            root.join(target).join("debug").join(&manifest.bridge)
        };
        bridge_args.extend([
            "--layout".into(),
            chosen,
            "--port".into(),
            ws.to_string(),
            "--arm-urdf".into(),
            root.join("models/rebot_arm/urdf/ReBot_Arm_DM.urdf")
                .display()
                .to_string(),
            "--humanoid-urdf".into(),
            root.join("models/rpo/urdf/rpo.urdf").display().to_string(),
        ]);
        if quiet {
            bridge_args.push("--quiet".into());
        }
        let mut cmd = Command::new(bridge.display().to_string(), bridge_args);
        cmd.background = true;
        out.push(cmd);
    } else {
        ensure!(
            bridge_args.is_empty() && chosen == layout,
            "--replay cannot use bridge options"
        );
        let path = root.join(replay);
        ensure!(
            dry || path.is_file(),
            "recording not found: {}",
            path.display()
        );
        replay = path.display().to_string();
    }
    let mut page = Command::new(
        "python3",
        vec![
            root.join("scripts/viewer-server.py").display().to_string(),
            port.to_string(),
            root.join("viewer").display().to_string(),
            replay.clone(),
        ],
    );
    page.background = true;
    out.push(page);
    println!(
        "viewer: http://localhost:{port}/?{}{}",
        if replay.is_empty() {
            "live"
        } else {
            "replay=replay.jsonl.gz"
        },
        if ws == 8124 {
            String::new()
        } else {
            format!("&ws=ws://localhost:{ws}")
        }
    );
    Ok(out)
}

fn main() -> anyhow::Result<()> {
    // SAFETY: these handlers only store an atomic flag and use the C signal ABI.
    unsafe {
        libc::signal(libc::SIGINT, stop as *const () as libc::sighandler_t);
        libc::signal(libc::SIGTERM, stop as *const () as libc::sighandler_t);
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut dry = false;
    let mut verbose = false;
    let mut addresses = BTreeMap::new();
    let mut key = std::env::var("FORE_SSH_KEY")
        .map(PathBuf::from)
        .unwrap_or_else(|_| root.join("vms/id_ed25519"));
    let mut positional = Vec::new();
    let mut arguments = std::env::args().skip(1);
    while let Some(arg) = arguments.next() {
        match arg.as_str() {
            "--help" | "-h" => {
                print!("{HELP}");
                return Ok(());
            }
            "--dry-run" => dry = true,
            "--verbose" => verbose = true,
            "--key" => key = arguments.next().context("--key needs a path")?.into(),
            "--node" => {
                let pair = arguments.next().context("--node needs NAME=IP")?;
                let (node, ip) = pair.split_once('=').context("--node needs NAME=IP")?;
                addresses.insert(node.to_owned(), ip.parse::<Ipv4Addr>()?.to_string());
            }
            _ => positional.push(arg),
        }
    }
    ensure!(positional.len() >= 2, "{HELP}");
    let (manifest, layout) = Manifest::select(root, &positional[0])?;
    let action = &positional[1];
    if action == "viewer" {
        let mut viewer_args = positional[2..].to_vec();
        if verbose {
            viewer_args.push("--verbose".into());
        }
        return execute(
            root,
            viewer(root, &manifest, &layout, &viewer_args, dry)?,
            dry,
            verbose,
        );
    }
    ensure!(
        action == "logs" || positional.len() == 2,
        "unexpected arguments; {HELP}"
    );
    let remote = matches!(
        action.as_str(),
        "push" | "start" | "stop" | "status" | "logs"
    );
    let leases =
        std::env::var("FORE_LEASES").unwrap_or_else(|_| "/var/lib/misc/dnsmasq.leases".into());
    for node in &manifest.nodes {
        if addresses.contains_key(node) {
            continue;
        }
        let ip = if dry || !remote {
            format!("<{node}-ip>")
        } else {
            fore_launch::node_address(
                &root.join("vms").join(node).join("output/options"),
                Path::new(&leases),
                node,
            )?
            .to_string()
        };
        addresses.insert(node.clone(), ip);
    }
    let robot_args = shell_words::split(&std::env::var("FORE_ROBOT_ARGS").unwrap_or_default())?;
    let deployment = Deployment {
        root,
        manifest: &manifest,
        layout: &layout,
        addresses,
        key,
        robot_args,
    };
    let sdp = std::env::var("QNX_SDP")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("qnx800")
        });
    execute(
        root,
        deployment.plan(action, &positional[2..], &sdp)?,
        dry,
        verbose,
    )
}

#[cfg(test)]
mod tests {
    use std::os::unix::process::ExitStatusExt;

    use super::*;

    #[test]
    fn reporting_is_quiet_unless_requested_or_failed() {
        let mut command =
            Command::new("ssh", vec!["root@192.0.2.1".into()]).summary("pushed to node1");
        let mut output = std::process::Output {
            status: std::process::ExitStatus::from_raw(0),
            stdout: b"remote output\n".to_vec(),
            stderr: b"remote diagnostic\n".to_vec(),
        };
        let report = |command: &Command, output: &std::process::Output, verbose| {
            let (mut out, mut err) = (Vec::new(), Vec::new());
            report_output(command, output, verbose, 1, &mut out, &mut err).unwrap();
            (
                String::from_utf8(out).unwrap(),
                String::from_utf8(err).unwrap(),
            )
        };
        assert_eq!(
            report(&command, &output, false),
            ("pushed to node1\n".into(), String::new())
        );
        let (out, err) = report(&command, &output, true);
        assert!(out.contains("remote output") && err.contains("remote diagnostic"));
        command.show_output = true;
        assert_eq!(report(&command, &output, false), (out, err));
        command.show_output = false;
        output.status = std::process::ExitStatus::from_raw(256);
        let (out, err) = report(&command, &output, false);
        assert_eq!(out, "remote output\n");
        assert!(err.contains(&command.display()) && err.contains("remote diagnostic"));
        assert!(!out.contains("pushed"));
    }
}
