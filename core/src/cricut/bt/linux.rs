//! BlueZ: the paired list over D-Bus, the link as a kernel RFCOMM socket.

use super::*;
use anyhow::{bail, ensure};
use dbus::arg::{prop_cast, PropMap};
use dbus::blocking::stdintf::org_freedesktop_dbus::ObjectManager;
use std::io::{Error, ErrorKind};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::time::{Duration, Instant};

pub fn paired() -> Result<Vec<Device>> {
    let bus = dbus::blocking::Connection::new_system()?;
    let objects = bus.with_proxy("org.bluez", "/", Duration::from_secs(5)).get_managed_objects()
        .context("Check that Bluetooth is on and BlueZ is running.")?;
    Ok(objects.into_values().filter_map(|mut interfaces| {
        let device: PropMap = interfaces.remove("org.bluez.Device1")?;
        if !prop_cast::<bool>(&device, "Paired").copied()? { return None; }
        let text = |key| prop_cast::<String>(&device, key).cloned();
        Some(Device { id: text("Address")?, name: text("Name").or_else(|| text("Alias"))? })
    }).collect())
}

const BTPROTO_RFCOMM: i32 = 3;

#[repr(C)]
struct Address {
    family: libc::sa_family_t,
    bdaddr: [u8; 6],
    channel: u8,
}

/// The serial port of an original Maker is channel 5. A Maker 3 may differ,
/// so look at the rest too. A closed channel refuses without side effects.
const CHANNELS: [u8; 10] = [5, 1, 2, 3, 4, 7, 8, 9, 10, 11];

pub fn open(address: [u8; 6]) -> Result<Box<dyn Wire>> {
    for channel in CHANNELS {
        match connect(address, channel) {
            Ok(socket) => return Ok(Box::new(Socket(socket))),
            Err(e) if e.raw_os_error() == Some(libc::ECONNREFUSED) => continue,
            Err(e) if matches!(e.raw_os_error(), Some(libc::EHOSTDOWN | libc::EHOSTUNREACH)) || e.kind() == ErrorKind::TimedOut => {
                bail!("The machine is out of reach. Turn it on and move closer.")
            }
            Err(e) if e.raw_os_error() == Some(libc::EBUSY) => bail!("The machine is in use by another app."),
            Err(e) => return Err(e).context("Bluetooth couldn't open the machine"),
        }
    }
    bail!("The machine has no serial port open. Restart it and try again.")
}

fn check(result: i32) -> std::io::Result<i32> {
    if result < 0 { Err(Error::last_os_error()) } else { Ok(result) }
}

fn wait(socket: &OwnedFd, events: i16, timeout: Duration) -> std::io::Result<bool> {
    let until = Instant::now() + timeout;
    loop {
        let left = until.saturating_duration_since(Instant::now()).as_millis().min(i32::MAX as u128) as i32;
        let mut fd = libc::pollfd { fd: socket.as_raw_fd(), events, revents: 0 };
        // SAFETY: one valid pollfd for the duration of the call.
        match check(unsafe { libc::poll(&mut fd, 1, left) }) {
            Ok(n) => return Ok(n > 0),
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
}

fn connect(address: [u8; 6], channel: u8) -> std::io::Result<OwnedFd> {
    let kind = libc::SOCK_STREAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK;
    // SAFETY: a fresh descriptor that nothing else owns.
    let socket = unsafe { OwnedFd::from_raw_fd(check(libc::socket(libc::AF_BLUETOOTH, kind, BTPROTO_RFCOMM))?) };
    let mut bdaddr = address;
    bdaddr.reverse();
    let target = Address { family: libc::AF_BLUETOOTH as _, bdaddr, channel };
    // SAFETY: the kernel copies `target`, whose layout matches sockaddr_rc.
    let result = check(unsafe {
        libc::connect(socket.as_raw_fd(), (&raw const target).cast(), size_of::<Address>() as _)
    });
    match result {
        Err(e) if matches!(e.raw_os_error(), Some(libc::EINPROGRESS | libc::EAGAIN)) => {}
        Err(e) => return Err(e),
        Ok(_) => return Ok(socket),
    }
    if !wait(&socket, libc::POLLOUT, Duration::from_secs(15))? { return Err(ErrorKind::TimedOut.into()); }
    let (mut error, mut size) = (0i32, size_of::<i32>() as libc::socklen_t);
    // SAFETY: both pointers are valid and `size` matches `error`.
    check(unsafe {
        libc::getsockopt(socket.as_raw_fd(), libc::SOL_SOCKET, libc::SO_ERROR, (&raw mut error).cast(), &mut size)
    })?;
    if error == 0 { Ok(socket) } else { Err(Error::from_raw_os_error(error)) }
}

struct Socket(OwnedFd);

impl Wire for Socket {
    fn write(&mut self, mut bytes: &[u8]) -> Result<()> {
        while !bytes.is_empty() {
            ensure!(wait(&self.0, libc::POLLOUT, Duration::from_secs(5))?, "The machine stopped accepting data.");
            // SAFETY: the pointer and length come from one live slice.
            let sent = unsafe { libc::send(self.0.as_raw_fd(), bytes.as_ptr().cast(), bytes.len(), libc::MSG_NOSIGNAL) };
            if sent >= 0 {
                bytes = &bytes[sent as usize..];
                continue;
            }
            let e = Error::last_os_error();
            if !matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) {
                return Err(e).context("Lost the Bluetooth connection");
            }
        }
        Ok(())
    }

    fn read(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>> {
        if !wait(&self.0, libc::POLLIN, timeout)? { return Ok(None); }
        let mut buffer = [0u8; 1024];
        // SAFETY: the pointer and length come from one live buffer.
        let got = unsafe { libc::recv(self.0.as_raw_fd(), buffer.as_mut_ptr().cast(), buffer.len(), 0) };
        match got {
            0 => bail!("Lost the Bluetooth connection"),
            n if n > 0 => Ok(Some(buffer[..n as usize].to_vec())),
            _ => {
                let e = Error::last_os_error();
                if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) { return Ok(None); }
                Err(e).context("Lost the Bluetooth connection")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_address_matches_the_kernels_layout() {
        assert_eq!((size_of::<Address>(), std::mem::offset_of!(Address, channel)), (10, 8));
    }

    /// Everything after the connection, over a socket pair.
    #[test]
    fn a_socket_moves_bytes_times_out_and_reports_a_hangup() {
        use std::io::{Read, Write};
        let (ours, mut theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        ours.set_nonblocking(true).unwrap();
        let mut socket = Socket(ours.into());
        assert!(socket.read(Duration::from_millis(5)).unwrap().is_none());
        socket.write(&[1, 2, 3]).unwrap();
        let mut got = [0; 3];
        theirs.read_exact(&mut got).unwrap();
        assert_eq!(got, [1, 2, 3]);
        theirs.write_all(&[9]).unwrap();
        assert_eq!(socket.read(Duration::from_secs(1)).unwrap().unwrap(), [9]);
        drop(theirs);
        assert!(socket.read(Duration::from_secs(1)).is_err());
        assert!(socket.write(&[1]).is_err());
    }
}
