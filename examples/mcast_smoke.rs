//! Smoke test for UDP multicast between nodes: how fore finds robots in a cell.
//!   mcast_smoke listen <group> <port> [seconds]
//!   mcast_smoke send <group> <port> [text]
//! `listen` exits with status 1 if nothing arrives. On a host with several networks, set MCAST_IF
//! to its address on the nodes' network (MCAST_IF=172.31.1.1): `listen` joins the group on that
//! network and `send` sends from that address.
use std::env::VarError;
use std::io::ErrorKind;
use std::net::Ipv4Addr;
use std::net::SocketAddrV4;
use std::net::UdpSocket;
use std::process::ExitCode;
use std::time::Duration;
use std::time::Instant;

const SENDS: usize = 3;

fn usage() -> ! {
    eprintln!("usage: mcast_smoke listen <group> <port> [seconds] | send <group> <port> [text]");
    eprintln!("       MCAST_IF=<local address> selects the network");
    std::process::exit(2);
}

fn main() -> std::io::Result<ExitCode> {
    let args: Vec<String> = std::env::args().collect();
    let (Some(mode), Some(Ok(group)), Some(Ok(port))) = (
        args.get(1),
        args.get(2).map(|s| s.parse::<Ipv4Addr>()),
        args.get(3).map(|s| s.parse::<u16>()),
    ) else {
        usage();
    };
    let interface = match std::env::var("MCAST_IF").map(|a| a.parse::<Ipv4Addr>()) {
        Ok(Ok(address)) => address,
        Err(VarError::NotPresent) => Ipv4Addr::UNSPECIFIED,
        Ok(Err(_)) | Err(VarError::NotUnicode(_)) => usage(),
    };
    match mode.as_str() {
        "listen" => {
            let seconds = match args.get(4).map(|s| s.parse::<u64>()) {
                None => 5,
                Some(Ok(seconds)) => seconds,
                Some(Err(_)) => usage(),
            };
            let socket = UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port))?;
            socket.join_multicast_v4(&group, &interface)?;
            socket.set_read_timeout(Some(Duration::from_millis(200)))?;
            println!("joined {group}:{port}");
            let until = Instant::now() + Duration::from_secs(seconds);
            let mut buf = [0u8; 1500];
            let mut count = 0;
            while Instant::now() < until {
                match socket.recv_from(&mut buf) {
                    Ok((n, from)) => {
                        count += 1;
                        println!("got {:?} from {from}", String::from_utf8_lossy(&buf[..n]));
                    }
                    Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                    Err(e) => return Err(e),
                }
            }
            println!("received {count}");
            if count == 0 {
                return Ok(ExitCode::FAILURE);
            }
        }
        "send" => {
            let text = args.get(4).map_or("fore!", String::as_str);
            let socket = UdpSocket::bind(SocketAddrV4::new(interface, 0))?;
            socket.set_multicast_ttl_v4(1)?;
            socket.set_multicast_loop_v4(true)?;
            for i in 0..SENDS {
                socket.send_to(
                    format!("{text} #{i}").as_bytes(),
                    SocketAddrV4::new(group, port),
                )?;
                std::thread::sleep(Duration::from_millis(100));
            }
            println!("sent {SENDS} to {group}:{port}");
        }
        _ => usage(),
    }
    Ok(ExitCode::SUCCESS)
}
