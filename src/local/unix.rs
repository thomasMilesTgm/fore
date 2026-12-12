//! Systems other than QNX: a Unix stream socket, for development and tests.
//!
//! The socket is `<name>.sock` in `$XDG_RUNTIME_DIR`, or in the system's temporary directory
//! when that is not set. A server holds a lock on `<name>.lock` beside it for as long as it
//! lives, so a socket file with no lock held is one a dead server left.

use std::env;
use std::ffi::CStr;
use std::ffi::OsStr;
use std::ffi::OsString;
use std::fs;
use std::fs::File;
use std::fs::Permissions;
use std::io;
use std::io::ErrorKind;
use std::io::Read;
use std::io::Write;
use std::iter;
use std::os::fd::AsRawFd;
use std::os::fd::RawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::SocketAddr;
use std::os::unix::net::UnixListener;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

use super::LocalError;
use super::REPLY_SIZE;
use super::REQUEST_SIZE;
use super::RawReply;
use super::RawRequest;
use super::lossy;
use crate::os::OsError;

const RUNTIME_DIRECTORY: &str = "XDG_RUNTIME_DIR";
/// Only the user that runs the server may connect.
const SOCKET_MODE: u32 = 0o600;
/// How long a client may take over the bytes of one request, or over reading its reply, before
/// the server drops it for the others' sake.
const CLIENT_STALL: Duration = Duration::from_millis(100);
/// A `poll` with no time limit.
const NO_TIMEOUT: libc::c_int = -1;
const MAX_CLIENTS: usize = 64;

/// The path of `<name><extension>` in the directory the sockets live in.
fn path(name: &CStr, extension: &str) -> PathBuf {
    let directory = env::var_os(RUNTIME_DIRECTORY)
        .filter(|directory| !directory.is_empty())
        .map_or_else(env::temp_dir, PathBuf::from);
    let mut file = OsString::from(OsStr::from_bytes(name.to_bytes()));
    file.push(extension);
    directory.join(file)
}

/// # Errors
/// [`LocalError::BadName`] when the path is too long for a socket's address.
fn socket_address(name: &CStr) -> Result<(PathBuf, SocketAddr), LocalError> {
    let path = path(name, ".sock");
    let address = SocketAddr::from_pathname(&path).map_err(|_| LocalError::BadName(lossy(name)))?;
    Ok((path, address))
}

fn os_error(call: &'static str) -> impl FnOnce(io::Error) -> LocalError {
    move |source| OsError { call, source }.into()
}

pub(super) struct Server {
    listener: UnixListener,
    clients: arrayvec::ArrayVec<(UnixStream, u64), MAX_CLIENTS>,
    path: PathBuf,
    /// Holds the lock on the name. Dropped last, so the socket file goes while it is held.
    _lock: File,
}

impl Server {
    pub(super) fn bind(name: &CStr) -> Result<Self, LocalError> {
        let (path, address) = socket_address(name)?;
        let lock = File::create(self::path(name, ".lock")).map_err(os_error("open"))?;
        // SAFETY: `flock` takes no pointers, and `lock` is an open file.
        let status = unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if let Err(error) = OsError::check("flock", status) {
            return Err(match error.source.kind() {
                ErrorKind::WouldBlock => LocalError::NameTaken(lossy(name)),
                _ => error.into(),
            });
        }
        match fs::remove_file(&path) {
            Err(source) if source.kind() != ErrorKind::NotFound => {
                return Err(os_error("unlink")(source));
            }
            Ok(()) | Err(_) => {}
        }
        let listener = UnixListener::bind_addr(&address).map_err(os_error("bind"))?;
        fs::set_permissions(&path, Permissions::from_mode(SOCKET_MODE))
            .map_err(os_error("chmod"))?;
        Ok(Self {
            listener,
            clients: arrayvec::ArrayVec::new(),
            path,
            _lock: lock,
        })
    }

    /// Blocks until one request has arrived and `respond`'s reply to it has been sent.
    /// `respond` takes the received and source lengths in bytes.
    pub(super) fn exchange(
        &mut self,
        mut respond: impl FnMut(RawRequest, usize, usize, u64) -> RawReply,
    ) -> Result<(), LocalError> {
        loop {
            let Some(index) = self.ready_client()? else {
                let (client, _) = self.listener.accept().map_err(os_error("accept"))?;
                client
                    .set_read_timeout(Some(CLIENT_STALL))
                    .and_then(|()| client.set_write_timeout(Some(CLIENT_STALL)))
                    .map_err(os_error("setsockopt"))?;
                // A full server refuses this connection; existing clients keep being served.
                let _ = self.clients.try_push((client, super::next_generation()));
                continue;
            };
            let mut request = [0; REQUEST_SIZE];
            let replied = self.clients[index]
                .0
                .read_exact(&mut request)
                .and_then(|()| {
                    let reply = respond(
                        RawRequest::from_bytes(request),
                        REQUEST_SIZE,
                        REQUEST_SIZE,
                        self.clients[index].1,
                    );
                    self.clients[index].0.write_all(&reply.to_bytes())
                });
            if replied.is_ok() {
                return Ok(());
            }
            // The client has left, or stalled: the others are not kept waiting for it.
            self.clients.swap_remove(index);
        }
    }

    /// Blocks until a client has sent something or left, or a new one is waiting to be
    /// accepted. Returns the client's index, or `None` for a new one.
    fn ready_client(&self) -> Result<Option<usize>, LocalError> {
        let descriptor = |fd: RawFd| libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let mut descriptors: arrayvec::ArrayVec<libc::pollfd, { MAX_CLIENTS + 1 }> = self
            .clients
            .iter()
            .map(|client| descriptor(client.0.as_raw_fd()))
            .chain(iter::once(descriptor(self.listener.as_raw_fd())))
            .collect();
        loop {
            // SAFETY: `descriptors` is valid to read and write for the count passed.
            let status = unsafe {
                libc::poll(
                    descriptors.as_mut_ptr(),
                    descriptors.len() as libc::nfds_t,
                    NO_TIMEOUT,
                )
            };
            match OsError::check("poll", status) {
                Err(error) if error.source.kind() == ErrorKind::Interrupted => {}
                Err(error) => return Err(error.into()),
                Ok(_) => {
                    return Ok(descriptors[..self.clients.len()]
                        .iter()
                        .position(|descriptor| descriptor.revents != 0));
                }
            }
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

pub(super) struct Client {
    /// `None` after a query that failed: the next one connects again, so that a late reply to
    /// the failed one is never taken for its own.
    server: Option<UnixStream>,
    address: SocketAddr,
    name: String,
    timeout: Duration,
    generation: u64,
}

impl Client {
    pub(super) fn connect(name: &CStr, timeout: Duration) -> Result<Self, LocalError> {
        let (_, address) = socket_address(name)?;
        let mut client = Self {
            server: None,
            address,
            name: lossy(name),
            timeout,
            generation: 0,
        };
        client.server = Some(client.open()?);
        Ok(client)
    }

    pub(super) fn generation(&self) -> u64 {
        self.generation
    }

    fn open(&mut self) -> Result<UnixStream, LocalError> {
        let server =
            UnixStream::connect_addr(&self.address).map_err(|source| match source.kind() {
                ErrorKind::NotFound | ErrorKind::ConnectionRefused => self.not_running(source),
                _ => os_error("connect")(source),
            })?;
        // The system refuses a timeout of zero, which `exchange` never waits out.
        if !self.timeout.is_zero() {
            server
                .set_read_timeout(Some(self.timeout))
                .and_then(|()| server.set_write_timeout(Some(self.timeout)))
                .map_err(os_error("setsockopt"))?;
        }
        self.generation = super::next_generation();
        Ok(server)
    }

    fn not_running(&self, source: io::Error) -> LocalError {
        LocalError::NotRunning {
            name: self.name.clone(),
            source,
        }
    }

    pub(super) fn exchange(&mut self, request: RawRequest) -> Result<RawReply, LocalError> {
        if self.timeout.is_zero() {
            return Err(LocalError::TimedOut);
        }
        let mut server = match self.server.take() {
            Some(server) => server,
            None => self.open()?,
        };
        let mut reply = [0; REPLY_SIZE];
        server
            .write_all(&request.to_bytes())
            .and_then(|()| server.read_exact(&mut reply))
            .map_err(|source| match source.kind() {
                ErrorKind::WouldBlock | ErrorKind::TimedOut => LocalError::TimedOut,
                _ => self.not_running(source),
            })?;
        self.server = Some(server);
        Ok(RawReply::from_bytes(reply))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_socket_file_a_dead_server_left_does_not_block_the_name() {
        let name = format!("fore-test-stale-{}", std::process::id());
        let name = super::super::checked(&name).expect("the name is one path component");
        let (path, _) = socket_address(&name).expect("the name is short");
        // Dropping a listener closes it but leaves its file behind.
        drop(UnixListener::bind(path).expect("the path is free"));
        Server::bind(&name).expect("no server holds the lock for the stale file");
    }
}
