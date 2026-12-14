#![cfg(all(feature = "bridge", target_os = "linux"))]

use std::io::BufRead;
use std::io::BufReader;
use std::net::TcpListener;
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::Child;
use std::process::Command;
use std::process::Stdio;
use std::sync::mpsc;
use std::time::Duration;
use std::time::Instant;

use fore::bridge::recording::Recording;

const DEADLINE: Duration = Duration::from_secs(10);

struct Run {
    child: Child,
    path: PathBuf,
}

impl Drop for Run {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.path);
    }
}

#[test]
fn signals_finish_gzip_with_the_served_frame() {
    [libc::SIGINT, libc::SIGTERM]
        .into_iter()
        .for_each(|signal| {
            let listener = TcpListener::bind("127.0.0.1:0").expect("reserve test port");
            let address = listener.local_addr().expect("test address");
            drop(listener);
            let path = std::env::temp_dir().join(format!(
                "fore-signal-{}-{signal}.jsonl.gz",
                std::process::id()
            ));
            let child = Command::new(env!("CARGO_BIN_EXE_fore-figure8-bridge"))
                .args([
                    "--simulate",
                    "--arm-urdf",
                    concat!(env!("CARGO_MANIFEST_DIR"), "/../../src/cells/arm.urdf"),
                    "--humanoid-urdf",
                    concat!(env!("CARGO_MANIFEST_DIR"), "/../../src/cells/humanoid.urdf"),
                    "--port",
                ])
                .arg(address.port().to_string())
                .arg("--record")
                .arg(&path)
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .expect("start bridge");
            let mut run = Run { child, path };
            let stderr = run.child.stderr.take().expect("piped stderr");
            let (send, receive) = mpsc::channel();
            std::thread::spawn(move || {
                for line in BufReader::new(stderr).lines() {
                    if line.expect("bridge stderr").contains("viewers connect") {
                        let _ = send.send(());
                        break;
                    }
                }
            });
            receive
                .recv_timeout(DEADLINE)
                .expect("bridge starts listening");
            let stream = TcpStream::connect(address).expect("connect to bridge");
            stream
                .set_read_timeout(Some(DEADLINE))
                .expect("bound socket reads");
            let (mut socket, _) = tungstenite::client(format!("ws://{address}/"), stream)
                .expect("WebSocket handshake");
            let hello = socket
                .read()
                .expect("hello")
                .into_text()
                .expect("text hello");
            let metadata: serde_json::Value = serde_json::from_str(&hello).expect("hello JSON");
            assert_eq!(metadata["hello"]["claim_check"], "golf_displacement");
            let frame = socket
                .read()
                .expect("frame")
                .into_text()
                .expect("text frame");
            let sample: serde_json::Value = serde_json::from_str(&frame).expect("frame JSON");
            assert_eq!(sample["metrics"].get("centre_line_violations"), None);
            // SAFETY: this is the child process still owned by Run, and a supported stop signal.
            assert_eq!(
                unsafe { libc::kill(run.child.id() as libc::pid_t, signal) },
                0
            );
            let deadline = Instant::now() + DEADLINE;
            let status = loop {
                if let Some(status) = run.child.try_wait().expect("child status") {
                    break status;
                }
                assert!(Instant::now() < deadline, "bridge did not stop");
                std::thread::yield_now();
            };
            assert!(status.success());
            let recording = Recording::read(std::fs::File::open(&run.path).expect("recording"))
                .expect("signal finalized gzip and recording");
            assert_eq!(recording.hello, hello.as_str());
            assert!(
                recording
                    .frames
                    .iter()
                    .any(|(_, stored)| stored == frame.as_str())
            );
        });
}
