//! Smoke test for std::net on QNX: TCP and UDP echo between two nodes.
//!   net_smoke listen <port>
//!   net_smoke send <host:port>
use std::io::Read;
use std::io::Write;
use std::net::TcpListener;
use std::net::TcpStream;
use std::net::UdpSocket;
use std::time::Duration;
use std::time::Instant;

fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    match (args.get(1).map(String::as_str), args.get(2)) {
        (Some("listen"), Some(port)) => listen(port),
        (Some("send"), Some(addr)) => send(addr),
        _ => {
            eprintln!("usage: net_smoke listen <port> | send <host:port>");
            std::process::exit(2);
        }
    }
}

fn listen(port: &str) -> std::io::Result<()> {
    let udp = UdpSocket::bind(format!("0.0.0.0:{port}"))?;
    std::thread::spawn(move || {
        let mut buf = [0u8; 1500];
        while let Ok((n, peer)) = udp.recv_from(&mut buf) {
            let _ = udp.send_to(&buf[..n], peer);
        }
    });
    let tcp = TcpListener::bind(format!("0.0.0.0:{port}"))?;
    println!("listening on tcp+udp :{port}");
    for stream in tcp.incoming() {
        let mut s = stream?;
        let mut buf = [0u8; 1500];
        let n = s.read(&mut buf)?;
        s.write_all(&buf[..n])?;
    }
    Ok(())
}

fn send(addr: &str) -> std::io::Result<()> {
    let msg = b"fore!";
    let mut buf = [0u8; 16];

    let t = Instant::now();
    let mut s = TcpStream::connect(addr)?;
    s.set_read_timeout(Some(Duration::from_secs(3)))?;
    s.write_all(msg)?;
    let n = s.read(&mut buf)?;
    assert_eq!(&buf[..n], msg, "tcp echo mismatch");
    println!("tcp ok  {:?}", t.elapsed());

    let t = Instant::now();
    let u = UdpSocket::bind("0.0.0.0:0")?;
    u.set_read_timeout(Some(Duration::from_secs(3)))?;
    u.send_to(msg, addr)?;
    let (n, _) = u.recv_from(&mut buf)?;
    assert_eq!(&buf[..n], msg, "udp echo mismatch");
    println!("udp ok  {:?}", t.elapsed());
    Ok(())
}
