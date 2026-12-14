use std::collections::BTreeMap;
use std::path::Path;

use fore_launch::Deployment;
use fore_launch::Manifest;
fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap()
}
fn normalized(args: &[String], remove: &[&str]) -> Vec<(String, String)> {
    assert_eq!(args.len() % 2, 0);
    let mut result = args
        .as_chunks::<2>()
        .0
        .iter()
        .filter(|p| !remove.contains(&p[0].as_str()))
        .map(|p| (p[0].clone(), p[1].clone()))
        .collect::<Vec<_>>();
    result.sort();
    result
}
#[test]
fn every_robot_matches_the_original_bash_arguments() -> anyhow::Result<()> {
    // Captured from scripts/demo's literal layouts and documented expansion rules before deletion.
    let old: serde_json::Value = serde_json::from_str(include_str!("legacy-commands.json"))?;
    for name in ["arms", "five", "jobs", "fore", "fore-deaf"] {
        let (manifest, layout) = Manifest::select(root(), name)?;
        let deploy = Deployment {
            root: root(),
            manifest: &manifest,
            layout: &layout,
            addresses: BTreeMap::from([
                ("node1".into(), "172.31.1.101".into()),
                ("node2".into(), "172.31.1.102".into()),
            ]),
            key: root().join("vms/id_ed25519"),
            robot_args: vec![],
        };
        assert_eq!(
            deploy.ssh_options(),
            vec![
                "-i",
                root().join("vms/id_ed25519").to_str().unwrap(),
                "-o",
                "IdentitiesOnly=yes",
                "-o",
                "StrictHostKeyChecking=no",
                "-o",
                "UserKnownHostsFile=/dev/null",
                "-o",
                "LogLevel=ERROR",
                "-o",
                "ConnectTimeout=8"
            ]
        );
        let expected = old[name].as_array().unwrap();
        assert_eq!(expected.len(), manifest.layouts[name].len());
        for (robot, expected) in manifest.layouts[name].iter().zip(expected) {
            assert_eq!(robot.id, expected["id"]);
            assert_eq!(robot.node, expected["node"]);
            let daemon: Vec<String> = serde_json::from_value(expected["daemon"].clone())?;
            assert_eq!(
                normalized(
                    &deploy.daemon_args(robot),
                    &["--config", "--model-root", "--ignore"]
                ),
                normalized(
                    &daemon,
                    &["--urdf", "--layout", "--arm-urdf", "--humanoid-urdf"]
                ),
                "{name}/{} daemon",
                robot.id
            );
            let controller: Vec<String> = serde_json::from_value(expected["controller"].clone())?;
            assert_eq!(
                normalized(&deploy.controller_args(robot), &[]),
                normalized(&controller, &[]),
                "{name}/{} controller",
                robot.id
            );
            assert_eq!(
                robot.ignore,
                if name == "fore-deaf" && robot.id == 22 {
                    Some(21)
                } else {
                    None
                }
            );
        }
        let start = deploy.plan("start", &[], Path::new("/sdp"))?;
        assert!(
            start
                .iter()
                .all(|c| c.program == "ssh" && !c.summary.is_empty())
        );
        if name == "fore" {
            assert!(
                start
                    .iter()
                    .any(|c| c.summary == "started controller 22 (target) on node2")
            );
        }
        for action in ["status", "logs"] {
            let commands = deploy.plan(action, &["node1".into()], Path::new("/sdp"))?;
            assert!(commands.iter().all(|c| c.show_output));
        }
        let scripts = start
            .iter()
            .map(|c| c.args.last().unwrap())
            .collect::<Vec<_>>();
        let first_controller = scripts.iter().position(|s| s.contains("robot=$!")).unwrap();
        assert_eq!(
            scripts[..first_controller]
                .iter()
                .filter(|s| s.contains("fored=$!"))
                .count(),
            expected.len()
        );
        assert_eq!(scripts[first_controller..].len(), expected.len());
        for s in &scripts[4..first_controller] {
            assert!(
                s.contains("fored: ready:")
                    && s.contains("attempt -lt 10")
                    && s.contains("kill -0 $fored")
                    && s.contains("head -n 10")
            );
        }
        for s in &scripts[first_controller..] {
            assert!(
                s.contains("sleep 1") && s.contains("kill -0 $robot") && s.contains("head -n 10")
            );
        }
        let push = deploy.plan("push", &[], Path::new("/sdp"))?;
        assert_eq!(
            push.iter()
                .filter(|c| c.program == "scp" && c.attempts == 6)
                .count(),
            4
        );
        let build = deploy.plan("build", &[], Path::new("/sdp"))?;
        let text = build[0].args.last().unwrap();
        for flag in [
            "/sdp/qnxsdp-env.sh",
            "+nightly",
            "--release",
            "x86_64-pc-qnx",
            "-Zbuild-std",
            "fored",
            &manifest.controller,
        ] {
            assert!(text.contains(flag));
        }
    }
    Ok(())
}
#[test]
fn dry_runs_never_need_a_lease_key_or_node() {
    for layout in [
        "figure8",
        "golf",
        "arms",
        "five",
        "jobs",
        "fore",
        "fore-deaf",
    ] {
        for action in ["build", "push", "start", "stop", "status", "logs", "viewer"] {
            let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_fore-launch"));
            command
                .args([layout, action, "--dry-run"])
                .env("FORE_LEASES", "/nonexistent/fore-test-leases")
                .env("FORE_SSH_KEY", "/nonexistent/fore-test-key");
            if action == "logs" {
                command.arg("node1");
            }
            if action == "viewer" {
                command.arg("--simulate");
            }
            let result = command.output().unwrap();
            assert!(
                result.status.success(),
                "{layout} {action}: {}",
                String::from_utf8_lossy(&result.stderr)
            );
            assert!(!result.stdout.is_empty());
        }
    }
}
#[test]
fn leases_and_shell_boundaries_are_explicit() -> anyhow::Result<()> {
    let leases = "10 aa 172.31.1.100 node1 *\n20 aa 172.31.1.101 * *\n99 cc 172.31.1.102 node1 *\n";
    assert_eq!(
        fore_launch::lease_address(leases, "aa")?.to_string(),
        "172.31.1.101"
    );
    assert!(fore_launch::lease_address(leases, "missing").is_err());
    let args = vec![
        "a b".into(),
        "it's $(not a command)".into(),
        "line\nbreak".into(),
    ];
    assert_eq!(shell_words::split(&fore_launch::shell(&args))?, args);
    Ok(())
}

#[test]
fn node_options_select_latest_mac_lease() -> anyhow::Result<()> {
    let dir = std::env::temp_dir().join(format!("fore-options-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("node1/output"))?;
    let options = dir.join("node1/output/options");
    let leases = dir.join("leases");
    std::fs::write(
        &options,
        "OPT_MACADDR='52:54:00:12:34:56'\nUNRELATED='ignored'\n",
    )?;
    std::fs::write(
        &leases,
        "30 52:54:00:12:34:56 172.31.1.103 * *\n10 52:54:00:12:34:56 172.31.1.101 old *\n99 52:54:00:99:99:99 172.31.1.199 node1 *\n20 52:54:00:12:34:56 172.31.1.102 other *\n",
    )?;
    assert_eq!(
        fore_launch::node_address(&options, &leases, "node1")?.to_string(),
        "172.31.1.103"
    );
    std::fs::write(&leases, "99 other 172.31.1.199 node1 *\n")?;
    assert!(
        fore_launch::node_address(&options, &leases, "node1")
            .unwrap_err()
            .to_string()
            .contains("--node node1=IP")
    );
    std::fs::write(&options, "OPT_MACADDR=''\n")?;
    assert!(fore_launch::node_address(&options, &leases, "node1").is_err());
    std::fs::remove_file(&options)?;
    assert!(fore_launch::node_address(&options, &leases, "node1").is_err());
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn override_and_verbose_work_in_dry_run() {
    let result = std::process::Command::new(env!("CARGO_BIN_EXE_fore-launch"))
        .args([
            "golf",
            "start",
            "--dry-run",
            "--verbose",
            "--node",
            "node1=192.0.2.1",
            "--node",
            "node2=192.0.2.2",
        ])
        .output()
        .unwrap();
    assert!(result.status.success());
    let text = String::from_utf8(result.stdout).unwrap();
    assert!(text.contains("root@192.0.2.1") && text.contains("root@192.0.2.2"));
    assert!(!text.contains("<node1-ip>"));
}
