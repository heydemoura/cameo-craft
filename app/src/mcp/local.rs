//! One opted-in window per user. The stdio process has no GUI, so closing an
//! agent or restarting its client cannot kill a window with unsaved work.
use crate::egui;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(3);
const KEY_LEN: usize = 32;
const OFF: &str = "Open Cameo Craft and allow access in Design → AI agents first.";

fn directory() -> io::Result<PathBuf> {
    let data = dirs::data_local_dir().ok_or_else(|| io::Error::other("Cannot find local app data"))?;
    Ok(data.join("Cameo Craft").join("mcp"))
}

pub(super) struct Endpoint {
    incoming: mpsc::Receiver<io::Result<TcpStream>>,
    _stop: mpsc::Sender<()>,
    key: [u8; KEY_LEN],
    path: PathBuf,
    // The separate lock keeps one window from deleting another's credentials.
    _lock: File,
}

impl Endpoint {
    pub(super) fn open(ctx: &egui::Context) -> io::Result<Self> {
        Self::at(&directory()?, ctx.clone())
    }

    fn at(dir: &Path, ctx: egui::Context) -> io::Result<Self> {
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(dir)?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join("window.lock"))?;
        lock.try_lock()
            .map_err(|_| io::Error::other("Turn off agent access in the other Cameo Craft window first."))?;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let mut key = [0; KEY_LEN];
        getrandom::fill(&mut key).map_err(|_| io::Error::other("Could not generate a local access key"))?;
        let path = dir.join("session");
        // Clean up after a crash. Never reuse keys or follow an existing symlink.
        match fs::remove_file(&path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        let mut opts = OpenOptions::new();
        opts.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        // Wait away from the render loop. Dropping the sender wakes the worker
        // on revocation even if no client has ever connected.
        let port = listener.local_addr()?.port();
        let (stop, shutdown) = mpsc::channel();
        let (send, incoming) = mpsc::sync_channel(1);
        std::thread::Builder::new().name("mcp-listener".into()).spawn(move || {
            loop {
                match listener.accept() {
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
                    result => {
                        let _ = send.try_send(result.map(|(s, _)| s));
                        ctx.request_repaint();
                    }
                }
                if !matches!(
                    shutdown.recv_timeout(Duration::from_millis(80)),
                    Err(mpsc::RecvTimeoutError::Timeout)
                ) {
                    break;
                }
            }
        })?;
        let endpoint = Self {
            incoming,
            _stop: stop,
            key,
            path,
            _lock: lock,
        };
        let mut f = opts.open(&endpoint.path)?;
        f.write_all(&port.to_be_bytes())?;
        f.write_all(&key)?;
        Ok(endpoint)
    }

    pub(super) fn accept(&self) -> io::Result<Option<(TcpStream, [u8; KEY_LEN])>> {
        match self.incoming.try_recv() {
            Ok(stream) => {
                let stream = stream?;
                stream.set_nonblocking(false)?;
                Ok(Some((stream, self.key)))
            }
            Err(mpsc::TryRecvError::Empty) => Ok(None),
            Err(_) => Err(io::Error::other("Local listener stopped. Enable access again.")),
        }
    }
}

impl Drop for Endpoint {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

pub(super) fn authenticate(mut socket: &TcpStream, key: [u8; KEY_LEN]) -> io::Result<()> {
    socket.set_read_timeout(Some(TIMEOUT))?;
    let mut received = [0; KEY_LEN];
    socket.read_exact(&mut received)?;
    // every byte is looked at, so how long it takes says nothing about the key
    if received.iter().zip(&key).fold(0, |all, (a, b)| all | (a ^ b)) != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    socket.set_read_timeout(None)?;
    socket.set_nodelay(true)?;
    socket.write_all(b"OK")
}

fn connect(dir: &Path) -> io::Result<TcpStream> {
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .open(dir.join("window.lock"))
        .map_err(|_| io::Error::other(OFF))?;
    match lock.try_lock() {
        Ok(()) => return Err(io::Error::other(OFF)),
        Err(std::fs::TryLockError::WouldBlock) => (),
        Err(std::fs::TryLockError::Error(err)) => return Err(err),
    }
    let mut port = [0; 2];
    let mut key = [0; KEY_LEN];
    let mut f = File::open(dir.join("session"))?;
    f.read_exact(&mut port)?;
    f.read_exact(&mut key)?;
    let mut socket = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, u16::from_be_bytes(port)).into(), TIMEOUT)?;
    socket.set_nodelay(true)?;
    socket.set_read_timeout(Some(TIMEOUT))?;
    socket.write_all(&key)?;
    let mut ack = [0; 2];
    if socket.read_exact(&mut ack).is_err() || &ack != b"OK" {
        return Err(io::Error::other(
            "Could not connect. Check that agent access is on and no other agent is connected.",
        ));
    }
    socket.set_read_timeout(None)?;
    Ok(socket)
}

// Explicit reads avoid a blocking socket-to-pipe splice holding the client’s
// stdout pipe while the client waits for a response before its next request.
fn relay(mut from: impl Read, mut to: impl Write) -> io::Result<()> {
    let mut buf = [0; 16 * 1024];
    loop {
        let n = match from.read(&mut buf) {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            other => other?,
        };
        if n == 0 {
            return Ok(());
        }
        to.write_all(&buf[..n])?;
        to.flush()?;
    }
}

pub(crate) fn bridge() -> io::Result<()> {
    let mut stream = connect(&directory()?)?;
    let mut input = stream.try_clone()?;
    std::thread::spawn(move || {
        let _ = relay(io::stdin().lock(), &mut input);
        let _ = input.shutdown(Shutdown::Write);
    });
    relay(&mut stream, io::stdout().lock())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_window_per_user_and_a_fresh_private_key_each_time() {
        let dir = tempfile::tempdir().unwrap();
        let first = Endpoint::at(dir.path(), egui::Context::default()).unwrap();
        assert!(Endpoint::at(dir.path(), egui::Context::default()).is_err());
        let key = first.key;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&first.path).unwrap().permissions().mode() & 0o077, 0);
        }
        drop(first);
        assert!(!dir.path().join("session").exists());
        assert!(connect(dir.path()).is_err());
        let next = Endpoint::at(dir.path(), egui::Context::default()).unwrap();
        assert_ne!(next.key, key);
        let bytes = fs::read(&next.path).unwrap();
        let port = u16::from_be_bytes([bytes[0], bytes[1]]);
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        stream.write_all(&key).unwrap();
        let socket = next.incoming.recv_timeout(TIMEOUT).unwrap().unwrap();
        let new_key = next.key;
        assert_eq!(
            authenticate(&socket, new_key).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
    }
}
