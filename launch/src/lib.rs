//! Pure deployment planning. Executing commands is deliberately separate from constructing them.
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::net::Ipv4Addr;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Context;
use anyhow::bail;
use anyhow::ensure;
use serde::Deserialize;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub package: String,
    pub controller: String,
    pub bridge: String,
    pub config: String,
    pub default_layout: String,
    pub nodes: Vec<String>,
    pub layouts: BTreeMap<String, Vec<Robot>>,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Robot {
    pub node: String,
    pub urdf: String,
    pub ignore: Option<u32>,
    pub id: u32,
    pub model: String,
    pub cell: u8,
    pub listen: Vec<u8>,
    pub base: String,
    pub script: String,
    pub seed: u32,
    pub yield_gap: Option<String>,
    pub restart_gap: Option<String>,
    pub port: u16,
    pub bus_port: u16,
    pub cpu: Option<u8>,
}
impl Manifest {
    pub fn select(root: &Path, name: &str) -> anyhow::Result<(Self, String)> {
        for entry in std::fs::read_dir(root.join("demos"))? {
            let entry = entry?;
            let path = entry.path().join("deployment.json");
            if !path.is_file() {
                continue;
            }
            let manifest: Self = serde_json::from_slice(&std::fs::read(path)?)?;
            if entry.file_name() == name || manifest.layouts.contains_key(name) {
                let layout = if manifest.layouts.contains_key(name) {
                    name.to_owned()
                } else {
                    manifest.default_layout.clone()
                };
                manifest.validate(&layout)?;
                return Ok((manifest, layout));
            }
        }
        bail!("unknown demo {name}; expected a demo directory or a deployment layout")
    }
    pub fn validate(&self, layout: &str) -> anyhow::Result<()> {
        let robots = self
            .layouts
            .get(layout)
            .context("layout absent from manifest")?;
        ensure!(!robots.is_empty(), "empty layout");
        for node in &self.nodes {
            ensure!(
                !node.is_empty()
                    && node
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                    && node.as_bytes()[0] != b'-',
                "invalid node name {node}"
            );
        }
        let mut ids = BTreeSet::new();
        let mut ports = BTreeSet::new();
        for robot in robots {
            ensure!(
                ids.insert(robot.id) && robot.id <= 99,
                "duplicate or out-of-range robot id"
            );
            ensure!(self.nodes.contains(&robot.node), "unknown robot node");
            ensure!(
                robot.cpu.is_none_or(|cpu| cpu < 4),
                "CPU outside the four-core node"
            );
            ensure!(robot.port != 0 && robot.bus_port != 0, "zero port");
            for port in [robot.port, robot.bus_port] {
                ensure!(
                    ports.insert((&robot.node, port)),
                    "port collision on {}",
                    robot.node
                );
            }
        }
        Ok(())
    }
}

/// Shell quoting is used only at shell boundaries (remote ssh commands and SDP sourcing).
pub fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}
pub fn shell(args: &[String]) -> String {
    args.iter().map(|s| quote(s)).collect::<Vec<_>>().join(" ")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    pub program: String,
    pub args: Vec<String>,
    pub attempts: u8,
    pub background: bool,
    pub summary: String,
    pub show_output: bool,
}
impl Command {
    pub fn new(program: impl Into<String>, args: Vec<String>) -> Self {
        Self {
            program: program.into(),
            args,
            attempts: 1,
            background: false,
            summary: String::new(),
            show_output: false,
        }
    }
    pub fn summary(mut self, summary: impl Into<String>) -> Self {
        self.summary = summary.into();
        self
    }
    pub fn display(&self) -> String {
        format!(
            "{} {}{}{}",
            quote(&self.program),
            shell(&self.args),
            if self.background { " &" } else { "" },
            if self.attempts > 1 {
                " # retry up to 6 times, 1s apart"
            } else {
                ""
            }
        )
    }
}

pub struct Deployment<'a> {
    pub root: &'a Path,
    pub manifest: &'a Manifest,
    pub layout: &'a str,
    pub addresses: BTreeMap<String, String>,
    pub key: PathBuf,
    pub robot_args: Vec<String>,
}
impl Deployment<'_> {
    pub fn ssh_options(&self) -> Vec<String> {
        vec![
            "-i".into(),
            self.key.display().to_string(),
            "-o".into(),
            "IdentitiesOnly=yes".into(),
            "-o".into(),
            "StrictHostKeyChecking=no".into(),
            "-o".into(),
            "UserKnownHostsFile=/dev/null".into(),
            "-o".into(),
            "LogLevel=ERROR".into(),
            "-o".into(),
            "ConnectTimeout=8".into(),
        ]
    }
    fn ssh(&self, node: &str, script: String) -> Command {
        let mut args = self.ssh_options();
        args.push(format!("root@{}", self.addresses[node]));
        args.push(script);
        Command::new("ssh", args)
    }
    pub fn common_args(&self, r: &Robot) -> Vec<String> {
        vec![
            "--id".into(),
            r.id.to_string(),
            "--model".into(),
            r.model.clone(),
            "--cell".into(),
            r.cell.to_string(),
            "--interface".into(),
            self.addresses[&r.node].clone(),
            "--bus-port".into(),
            r.bus_port.to_string(),
        ]
    }
    pub fn daemon_args(&self, r: &Robot) -> Vec<String> {
        let mut a = self.common_args(r);
        a.extend([
            "--config".into(),
            format!("/data/{}-daemon.json", self.manifest.package),
            "--model-root".into(),
            "/data".into(),
            "--port".into(),
            r.port.to_string(),
        ]);
        for p in &self.manifest.layouts[self.layout] {
            if p.id != r.id && (p.cell == r.cell || r.listen.contains(&p.cell)) {
                a.extend([
                    "--peer".into(),
                    format!("{}@{}:{}", p.id, self.addresses[&p.node], p.port),
                ]);
            }
        }
        for p in &self.manifest.layouts[self.layout] {
            a.extend([
                "--expect".into(),
                format!("{}@{}@{}", p.id, p.model, p.base),
            ]);
        }
        for cell in &r.listen {
            a.extend(["--listen-cell".into(), cell.to_string()]);
        }
        if let Some(cpu) = r.cpu {
            a.extend(["--cpu".into(), cpu.to_string()]);
        }
        if let Some(ignored) = r.ignore {
            a.extend(["--ignore".into(), ignored.to_string()]);
        }
        a
    }
    pub fn controller_args(&self, r: &Robot) -> Vec<String> {
        let mut a = self.common_args(r);
        a.extend([
            "--urdf".into(),
            urdf(r).into(),
            "--layout".into(),
            self.layout.into(),
            "--base".into(),
            r.base.clone(),
            "--script".into(),
            r.script.clone(),
            "--seed".into(),
            r.seed.to_string(),
        ]);
        if let Some(gap) = &r.yield_gap {
            a.extend([
                "--yield-to".into(),
                "10".into(),
                "--yield-gap".into(),
                gap.clone(),
            ]);
        }
        if let Some(gap) = &r.restart_gap {
            a.extend(["--restart-gap".into(), gap.clone()]);
        }
        a.extend(self.robot_args.clone());
        a
    }
    pub fn plan(&self, action: &str, extra: &[String], sdp: &Path) -> anyhow::Result<Vec<Command>> {
        self.manifest.validate(self.layout)?;
        let mut out = Vec::new();
        match action {
            "build" => {
                let args = vec![
                    "cargo".into(),
                    "+nightly".into(),
                    "build".into(),
                    "--release".into(),
                    "--target".into(),
                    "x86_64-pc-qnx".into(),
                    "-Zbuild-std".into(),
                    "-p".into(),
                    "fore".into(),
                    "--bin".into(),
                    "fored".into(),
                    "-p".into(),
                    self.manifest.package.clone(),
                    "--bin".into(),
                    self.manifest.controller.clone(),
                ];
                out.push(
                    Command::new(
                        "bash",
                        vec![
                            "-c".into(),
                            format!(
                                "source {} >/dev/null && {}",
                                quote(&sdp.join("qnxsdp-env.sh").display().to_string()),
                                shell(&args)
                            ),
                        ],
                    )
                    .summary(format!("built {} and fored", self.manifest.controller)),
                );
            }
            "push" => {
                let archive = self
                    .root
                    .join("target/demo-models.tar")
                    .display()
                    .to_string();
                out.push(
                    Command::new(
                        "python3",
                        vec![
                            self.root.join("scripts/model-files").display().to_string(),
                            "--archive".into(),
                            archive.clone(),
                            self.root
                                .join("models/rebot_arm/urdf/ReBot_Arm_DM.urdf")
                                .display()
                                .to_string(),
                            self.root
                                .join("models/rpo/urdf/rpo.urdf")
                                .display()
                                .to_string(),
                        ],
                    )
                    .summary("packed models"),
                );
                for node in &self.manifest.nodes {
                    let mut args = self.ssh_options();
                    for bin in ["fored", &self.manifest.controller] {
                        args.push(
                            self.root
                                .join(format!("target/x86_64-pc-qnx/release/{bin}"))
                                .display()
                                .to_string(),
                        );
                    }
                    args.extend([
                        archive.clone(),
                        format!("root@{}:/data/", self.addresses[node]),
                    ]);
                    let mut copy =
                        Command::new("scp", args).summary(format!("copied files to {node}"));
                    copy.attempts = 6;
                    out.push(copy);
                    let mut args = self.ssh_options();
                    args.extend([
                        self.root.join(&self.manifest.config).display().to_string(),
                        format!(
                            "root@{}:/data/{}-daemon.json",
                            self.addresses[node], self.manifest.package
                        ),
                    ]);
                    let mut copy =
                        Command::new("scp", args).summary(format!("copied files to {node}"));
                    copy.attempts = 6;
                    out.push(copy);
                    out.push(self.ssh(node,"mkdir -p /data/models && tar -xf /data/demo-models.tar -C /data/models".into()).summary(format!("pushed to {node}")));
                }
            }
            "stop" | "start" => {
                let mut programs = vec!["fore-robot".to_owned(), "fored".to_owned()];
                for entry in std::fs::read_dir(self.root.join("demos"))? {
                    let path = entry?.path().join("deployment.json");
                    if path.is_file() {
                        let m: Manifest = serde_json::from_slice(&std::fs::read(path)?)?;
                        programs.push(m.controller);
                    }
                }
                programs.sort();
                programs.dedup();
                let slay = programs
                    .iter()
                    .map(|p| format!("slay -f {} >/dev/null 2>&1", quote(p)))
                    .collect::<Vec<_>>()
                    .join("; ");
                let grep = programs
                    .iter()
                    .map(|p| format!("-e {}", quote(p)))
                    .collect::<Vec<_>>()
                    .join(" ");
                for node in &self.manifest.nodes {
                    out.push(self.ssh(node,format!("{slay}\nfor second in 1 2 3 4 5 6 7 8 9 10; do\n pidin -F \"%N\" | grep -q -w {grep} || exit 0\n sleep 1\ndone\necho 'fore processes still running after 10 s' >&2\nexit 1")).summary(format!("stopped on {node}")));
                }
                if action == "stop" {
                    return Ok(out);
                }
                for node in &self.manifest.nodes {
                    out.push(
                        self.ssh(
                            node,
                            "rm -f /data/log/fored-*.log /data/log/fore-robot-*.log".into(),
                        )
                        .summary(format!("cleared logs on {node}")),
                    );
                }
                let robots = &self.manifest.layouts[self.layout];
                for r in robots {
                    let args = self.daemon_args(r);
                    out.push(self.ssh(&r.node,format!("[ -x /data/fored ] && [ -x /data/{} ] && [ -f {} ] && [ -f /data/{}-daemon.json ] || {{ echo 'programs, config or URDFs missing' >&2; exit 1; }}\nmkdir -p /data/log\n/data/fored {} >/data/log/fored-{}.log 2>&1 </dev/null &\nfored=$!\nattempt=0\nwhile kill -0 $fored 2>/dev/null && [ $attempt -lt 10 ]; do\n grep -q 'fored: ready:' /data/log/fored-{}.log && exit 0\n sleep 1\n attempt=$((attempt + 1))\ndone\nhead -n 10 /data/log/fored-{}.log\nexit 1",self.manifest.controller,quote(urdf(r)),self.manifest.package,shell(&args),r.id,r.id,r.id)).summary(format!("started daemon {} ({}) on {}", r.id, r.model, r.node)));
                }
                for r in robots {
                    out.push(self.ssh(&r.node,format!("/data/{} {} >/data/log/fore-robot-{}.log 2>&1 </dev/null &\nrobot=$!\nsleep 1\nkill -0 $robot 2>/dev/null && exit 0\nhead -n 10 /data/log/fore-robot-{}.log\nexit 1",self.manifest.controller,shell(&self.controller_args(r)),r.id,r.id)).summary(format!("started controller {} ({}) on {}", r.id, r.model, r.node)));
                }
            }
            "status" => {
                for node in &self.manifest.nodes {
                    out.push(self.ssh(node,"pidin -F \"%a %N %p %J %h\" | grep fore\nfor log in /data/log/*.log; do\n [ -f \"$log\" ] && echo \"$log: $(tail -n 1 \"$log\")\"\ndone\ntrue".into()));
                }
            }
            "logs" => {
                let node = extra.first().context("logs needs node1 or node2")?;
                ensure!(self.manifest.nodes.contains(node), "unknown node {node}");
                let lines = extra
                    .get(1)
                    .map(|s| s.parse::<u32>())
                    .transpose()?
                    .unwrap_or(20);
                out.push(self.ssh(node,format!("for log in /data/log/*.log; do\n [ -f \"$log\" ] && {{ echo \"== $log\"; tail -n {lines} \"$log\"; }}\ndone\ntrue")));
            }
            _ => bail!("unknown action {action}"),
        }
        for command in &mut out {
            if matches!(action, "status" | "logs") {
                command.show_output = true;
            }
        }
        Ok(out)
    }
}
pub fn urdf(r: &Robot) -> &str {
    &r.urdf
}

/// Read exactly the node's options file; never source shell code or scan the VM directory.
pub fn node_address(options: &Path, leases: &Path, node: &str) -> anyhow::Result<Ipv4Addr> {
    let options_text = std::fs::read_to_string(options)
        .with_context(|| format!("reading {}; supply --node {node}=IP", options.display()))?;
    let mac = options_text
        .lines()
        .find_map(|line| {
            line.strip_prefix("OPT_MACADDR='")?
                .split_once('\'')
                .map(|(mac, _)| mac)
        })
        .filter(|mac| !mac.is_empty())
        .with_context(|| format!("no MAC address in {}", options.display()))?;
    let text = std::fs::read_to_string(leases)
        .with_context(|| format!("reading {}; supply --node {node}=IP", leases.display()))?;
    lease_address(&text, mac)
        .with_context(|| format!("no DHCP lease for {node}; supply --node {node}=IP"))
}

/// Match the lease with the latest expiry for the node's MAC, independent of hostname.
pub fn lease_address(text: &str, mac: &str) -> anyhow::Result<Ipv4Addr> {
    text.lines()
        .filter_map(|line| {
            let columns = line.split_whitespace().collect::<Vec<_>>();
            if columns.len() < 3 || columns[1] != mac {
                return None;
            }
            Some((
                columns[0].parse::<u64>().ok()?,
                columns[2].parse::<Ipv4Addr>().ok()?,
            ))
        })
        .max_by_key(|(expires, _)| *expires)
        .map(|(_, ip)| ip)
        .with_context(|| format!("no DHCP lease for MAC {mac}"))
}
