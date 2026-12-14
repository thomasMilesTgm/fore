#![cfg(unix)]
use std::net::TcpListener;
use std::net::TcpStream;
use std::process::Command;
use std::process::Stdio;
use std::time::Duration;
use std::time::Instant;

#[test]
fn replay_server_exits_and_releases_its_port_with_launcher() -> anyhow::Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    drop(listener);
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_fore-launch"))
        .args(["jobs", "viewer", "--replay"])
        .arg(root.join("viewer/recordings/demo.jsonl.gz"))
        .args(["--port", &port.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let deadline = Instant::now() + Duration::from_secs(10);
    while TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port)).is_err() {
        if Instant::now() >= deadline || child.try_wait()?.is_some() {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("replay server did not start");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    // SAFETY: this PID is the child owned by this test.
    unsafe {
        libc::kill(child.id() as libc::pid_t, libc::SIGTERM);
    }
    while child.try_wait()?.is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("launcher did not stop");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(child.wait()?.success());
    assert!(
        TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port)).is_err(),
        "page child still running"
    );
    Ok(())
}
