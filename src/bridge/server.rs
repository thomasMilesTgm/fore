//! The WebSocket the viewer connects to.
//!
//! One thread accepts connections and each client has a thread of its own. A client is sent the
//! hello, then every frame; what it sends is read as a command.

use std::io;
use std::io::Read;
use std::io::Write;
use std::net::SocketAddr;
use std::net::TcpListener;
use std::net::TcpStream;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::sync::mpsc::SyncSender;
use std::sync::mpsc::TryRecvError;
use std::sync::mpsc::TrySendError;
use std::sync::mpsc::sync_channel;
use std::thread;
use std::time::Duration;
use std::time::Instant;

use tungstenite::Message;
use tungstenite::Utf8Bytes;
use tungstenite::handshake::server::ErrorResponse;
use tungstenite::handshake::server::Request;
use tungstenite::handshake::server::Response;
use tungstenite::http::StatusCode;
use tungstenite::http::header::ORIGIN;

use crate::bridge::Input;
use crate::bridge::Inputs;
use crate::bridge::frame::parse_command;

/// How many frames wait for a client that is slow to take them. Later ones are dropped for it.
const CLIENT_QUEUE: usize = 4;
const MAX_CLIENTS: usize = 16;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(2);
const ACCEPT_BACKOFF: Duration = Duration::from_millis(100);

struct ActiveClient(Arc<AtomicUsize>);
impl Drop for ActiveClient {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}
/// How long a client's thread waits for a command before it looks for a frame to send.
const CLIENT_POLL: Duration = Duration::from_millis(5);
/// How long a client may take to accept one frame before it is dropped.
const WRITE_TIMEOUT: Duration = Duration::from_secs(2);
/// Pages from these hosts may connect: the viewer is served on this machine.
const LOCAL_HOSTS: [&str; 3] = ["localhost", "127.0.0.1", "[::1]"];

#[derive(Debug, thiserror::Error)]
pub enum ServerError {
    #[error("could not listen for the viewer on {address}")]
    Listen {
        address: SocketAddr,
        source: io::Error,
    },
    #[error("could not start the thread that accepts viewers")]
    Thread(#[source] io::Error),
}

type Clients = Arc<Mutex<Vec<SyncSender<Utf8Bytes>>>>;

pub struct Server {
    clients: Clients,
}

impl Server {
    /// Listens on `address`. Each client is sent `hello` first, and its commands go to `inputs`.
    pub fn start(address: SocketAddr, hello: String, inputs: Inputs) -> Result<Self, ServerError> {
        let listener =
            TcpListener::bind(address).map_err(|source| ServerError::Listen { address, source })?;
        let clients = Clients::default();
        let hello = Utf8Bytes::from(hello);
        let accepted = Arc::clone(&clients);
        thread::Builder::new()
            .name("accept".to_owned())
            .spawn(move || {
                let active = Arc::new(AtomicUsize::new(0));
                for stream in listener.incoming() {
                    let stream = match stream {
                        Ok(stream) => stream,
                        Err(error) => {
                            eprintln!("fore-bridge: accept: {error}");
                            thread::sleep(ACCEPT_BACKOFF);
                            continue;
                        }
                    };
                    if active.load(Ordering::Relaxed) >= MAX_CLIENTS {
                        continue;
                    }
                    active.fetch_add(1, Ordering::Relaxed);
                    let guard = ActiveClient(active.clone());
                    let (frames, queue) = sync_channel(CLIENT_QUEUE);
                    let (hello, inputs) = (hello.clone(), inputs.clone());
                    let serving =
                        thread::Builder::new()
                            .name("client".to_owned())
                            .spawn(move || {
                                let _guard = guard;
                                // A client that fails is a client that has gone.
                                let _ = serve(stream, hello, &queue, &inputs);
                            });
                    if serving.is_ok() {
                        lock(&accepted).push(frames);
                    }
                }
            })
            .map_err(ServerError::Thread)?;
        Ok(Self { clients })
    }

    pub fn connected(&self) -> usize {
        lock(&self.clients).len()
    }

    /// Queues `frame` for every client and returns how many are connected.
    pub fn broadcast(&self, frame: String) -> usize {
        let frame = Utf8Bytes::from(frame);
        let mut clients = lock(&self.clients);
        clients.retain(|client| {
            !matches!(
                client.try_send(frame.clone()),
                Err(TrySendError::Disconnected(_))
            )
        });
        clients.len()
    }
}

fn lock(clients: &Clients) -> std::sync::MutexGuard<'_, Vec<SyncSender<Utf8Bytes>>> {
    // The list is only pushed to and filtered, so it is whole even after a panic.
    clients.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Refuses a page that was not served from this machine, so that no other site a browser has
/// open can reach the robots through it.
fn local_origin(request: &Request, response: Response) -> Result<Response, ErrorResponse> {
    let local = request.headers().get(ORIGIN).is_none_or(|origin| {
        origin.to_str().is_ok_and(|origin| {
            origin.parse::<tungstenite::http::Uri>().is_ok_and(|uri| {
                matches!(uri.scheme_str(), Some("http" | "https"))
                    && uri.host().is_some_and(|host| LOCAL_HOSTS.contains(&host))
                    && uri.path() == "/"
                    && uri.query().is_none()
                    && uri.authority().is_some_and(|a| !a.as_str().contains('@'))
            })
        })
    });
    match local {
        true => Ok(response),
        false => {
            let mut refusal = ErrorResponse::new(Some("the viewer must be local".to_owned()));
            *refusal.status_mut() = StatusCode::FORBIDDEN;
            Err(refusal)
        }
    }
}

struct HandshakeStream {
    stream: TcpStream,
    deadline: Option<Instant>,
}

impl HandshakeStream {
    fn remaining(&self, now: Instant) -> io::Result<Option<Duration>> {
        self.deadline
            .map(|deadline| {
                deadline
                    .checked_duration_since(now)
                    .filter(|remaining| !remaining.is_zero())
                    .ok_or_else(|| {
                        io::Error::new(io::ErrorKind::TimedOut, "handshake deadline expired")
                    })
            })
            .transpose()
    }
}

impl Read for HandshakeStream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if let Some(remaining) = self.remaining(Instant::now())? {
            self.stream.set_read_timeout(Some(remaining))?;
        }
        self.stream.read(buffer)
    }
}

impl Write for HandshakeStream {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        if let Some(remaining) = self.remaining(Instant::now())? {
            self.stream.set_write_timeout(Some(remaining))?;
        }
        self.stream.write(buffer)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

fn serve(
    stream: TcpStream,
    hello: Utf8Bytes,
    frames: &std::sync::mpsc::Receiver<Utf8Bytes>,
    inputs: &Inputs,
) -> Result<(), tungstenite::Error> {
    stream.set_nodelay(true)?;
    let deadline = Instant::now() + HANDSHAKE_TIMEOUT;
    stream.set_write_timeout(Some(WRITE_TIMEOUT))?;
    let mut socket = tungstenite::accept_hdr(
        HandshakeStream {
            stream,
            deadline: Some(deadline),
        },
        local_origin,
    )
    .map_err(|error| match error {
        tungstenite::HandshakeError::Failure(error) => error,
        tungstenite::HandshakeError::Interrupted(_) => tungstenite::Error::ConnectionClosed,
    })?;
    socket.get_mut().deadline = None;
    socket
        .get_ref()
        .stream
        .set_read_timeout(Some(CLIENT_POLL))?;
    socket
        .get_ref()
        .stream
        .set_write_timeout(Some(WRITE_TIMEOUT))?;
    socket.send(Message::Text(hello))?;
    let (reply, replies) = sync_channel::<String>(CLIENT_QUEUE);
    loop {
        while let Ok(reply) = replies.try_recv() {
            socket.send(Message::Text(reply.into()))?;
        }
        match socket.read() {
            Ok(Message::Text(text)) => match parse_command(&text) {
                Ok(command) => {
                    if !inputs.try_send(Input::Command {
                        command,
                        reply: reply.clone(),
                    }) {
                        socket.send(Message::Text(
                            r#"{"error":"bridge input queue is full"}"#.into(),
                        ))?;
                    }
                }
                Err(error) => {
                    let reply = serde_json::json!({ "error": error.to_string() });
                    socket.send(Message::Text(reply.to_string().into()))?;
                }
            },
            Ok(Message::Close(_)) => return Ok(()),
            Ok(_) => {}
            Err(tungstenite::Error::Io(error))
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) => {}
            Err(error) => return Err(error),
        }
        loop {
            match frames.try_recv() {
                Ok(frame) => socket.send(Message::Text(frame))?,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return Ok(()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handshake_deadline_is_not_renewed_by_progress() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("loopback binds");
        let stream =
            TcpStream::connect(listener.local_addr().expect("listener address")).expect("connects");
        let now = Instant::now();
        let stream = HandshakeStream {
            stream,
            deadline: Some(now + HANDSHAKE_TIMEOUT),
        };
        assert_eq!(
            stream.remaining(now).expect("before deadline"),
            Some(HANDSHAKE_TIMEOUT)
        );
        assert_eq!(
            stream
                .remaining(now + Duration::from_secs(1))
                .expect("one second left"),
            Some(Duration::from_secs(1))
        );
        assert_eq!(
            stream
                .remaining(now + HANDSHAKE_TIMEOUT)
                .expect_err("deadline reached")
                .kind(),
            io::ErrorKind::TimedOut
        );
    }

    #[test]
    fn origin_allows_only_local_http_pages() {
        for (origin, allowed) in [
            ("http://localhost:8123", true),
            ("https://127.0.0.1", true),
            ("http://[::1]:8123", true),
            ("http://localhost.evil:8123", false),
            ("http://localhost:8123@evil", false),
            ("http://evil", false),
            ("null", false),
            ("file://localhost", false),
            ("http://localhost/path", false),
        ] {
            let request = Request::builder()
                .header(ORIGIN, origin)
                .body(())
                .expect("test origin is a valid header");
            let response = Response::new(());
            assert_eq!(
                local_origin(&request, response).is_ok(),
                allowed,
                "{origin}"
            );
        }
    }
}
