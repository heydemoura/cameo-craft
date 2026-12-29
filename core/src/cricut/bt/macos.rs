//! IOBluetooth delivers its events to the main thread's run loop, which the
//! app's window already uses. So the link lives in a helper: this same
//! program, started with [`ARG`], passing bytes through its pipes.

use super::*;
use anyhow::{bail, ensure};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol};
use objc2::{define_class, msg_send, AllocAnyThread};
use objc2_foundation::{NSArray, NSDate, NSRunLoop, NSString};
use objc2_io_bluetooth::{IOBluetoothDevice, IOBluetoothRFCOMMChannel, IOBluetoothSDPUUID};
use std::ffi::c_void;
use std::io::{Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, TryRecvError};
use std::time::Duration;

const ARG: &str = "--cricut-bluetooth";
const LIST: &str = "list";
/// Sent once the channel is open, before any byte from the machine.
const OPEN: u8 = b'+';

fn helper(what: &str) -> Result<Command> {
    let mut command = Command::new(std::env::current_exe()?);
    command.args([ARG, what]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    Ok(command)
}

pub fn paired() -> Result<Vec<Device>> {
    let mut command = helper(LIST)?;
    let out = command.stdin(Stdio::null()).output()?;
    ensure!(out.status.success(), "Allow Cameo Craft to use Bluetooth in System Settings.");
    Ok(String::from_utf8_lossy(&out.stdout).lines().filter_map(|line| {
        let (id, name) = line.split_once('\t')?;
        Some(Device { id: id.into(), name: name.into() })
    }).collect())
}

pub fn open(address: [u8; 6]) -> Result<Box<dyn Wire>> {
    let mut child = helper(&text(address))?.spawn()?;
    let stdin = child.stdin.take();
    let (mut out, mut err) = (child.stdout.take().expect("piped"), child.stderr.take().expect("piped"));
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buffer = [0; 1024];
        while let Ok(n @ 1..) = out.read(&mut buffer) {
            if tx.send(buffer[..n].to_vec()).is_err() { return; }
        }
    });
    let mut link = Pipe { child, stdin, rx, early: None };
    match link.rx.recv_timeout(Duration::from_secs(25)) {
        Ok(first) if first[0] == OPEN => {
            link.early = (first.len() > 1).then(|| first[1..].to_vec());
            Ok(Box::new(link))
        }
        Err(RecvTimeoutError::Timeout) => bail!("The machine is out of reach. Turn it on and move closer."),
        _ => {
            let mut why = String::new();
            let _ = err.read_to_string(&mut why);
            bail!("{}", if why.trim().is_empty() { "Bluetooth couldn't open the machine." } else { why.trim() })
        }
    }
}

struct Pipe {
    child: Child,
    stdin: Option<ChildStdin>,
    rx: mpsc::Receiver<Vec<u8>>,
    early: Option<Vec<u8>>,
}

impl Drop for Pipe {
    fn drop(&mut self) {
        // Closing its input lets the helper close the channel properly.
        self.stdin = None;
        for _ in 0..30 {
            if !matches!(self.child.try_wait(), Ok(None)) { return; }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Wire for Pipe {
    fn write(&mut self, bytes: &[u8]) -> Result<()> {
        let pipe = self.stdin.as_mut().context("Lost the Bluetooth connection")?;
        pipe.write_all(bytes).and_then(|()| pipe.flush()).context("Lost the Bluetooth connection")
    }

    fn read(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>> {
        if let Some(bytes) = self.early.take() { return Ok(Some(bytes)); }
        match self.rx.recv_timeout(timeout) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => bail!("Lost the Bluetooth connection"),
        }
    }
}

// Below runs only in the helper process, on its main thread.

static CLOSED: AtomicBool = AtomicBool::new(false);

define_class!(
    // SAFETY: NSObject has no subclassing rules and this class has no state.
    #[unsafe(super(NSObject))]
    #[name = "CameoCraftRfcomm"]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    impl Delegate {
        #[unsafe(method(rfcommChannelData:data:length:))]
        fn data(&self, _channel: *mut AnyObject, data: *mut c_void, length: usize) {
            // SAFETY: IOBluetooth passes `length` readable bytes for this call.
            let bytes = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), length) };
            let mut out = std::io::stdout().lock();
            if out.write_all(bytes).and_then(|()| out.flush()).is_err() { CLOSED.store(true, Ordering::SeqCst); }
        }

        #[unsafe(method(rfcommChannelClosed:))]
        fn closed(&self, _channel: *mut AnyObject) {
            CLOSED.store(true, Ordering::SeqCst);
        }
    }
);

pub fn bridge() -> bool {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() != Some(ARG) { return false; }
    let result = match args.next().as_deref() {
        Some(LIST) => list(),
        Some(id) => super::address(id).context("Not a Bluetooth address.").and_then(|_| relay(id)),
        None => Ok(()),
    };
    if let Err(e) = result {
        eprintln!("{e:#}");
        std::process::exit(1);
    }
    true
}

fn list() -> Result<()> {
    // SAFETY: documented to return an array of IOBluetoothDevice, or nil.
    let devices: Option<Retained<NSArray<IOBluetoothDevice>>> = unsafe { msg_send![objc2::class!(IOBluetoothDevice), pairedDevices] };
    for device in devices.iter().flat_map(|all| all.iter()) {
        // SAFETY: both getters return an autoreleased string or nil.
        let (id, name): (Option<Retained<NSString>>, Option<Retained<NSString>>) =
            unsafe { (msg_send![&device, addressString], msg_send![&device, name]) };
        if let (Some(id), Some(name)) = (id, name) {
            println!("{}\t{}", id.to_string().to_uppercase().replace('-', ":"), name.to_string().replace(['\t', '\n'], " "));
        }
    }
    Ok(())
}

fn turn(seconds: f64) {
    NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(seconds));
}

fn relay(id: &str) -> Result<()> {
    let id = NSString::from_str(&id.replace(':', "-"));
    // SAFETY: standard IOBluetooth calls on the main thread. `delegate` and
    // `channel` stay alive until the channel is closed below.
    unsafe {
        let device: Option<Retained<IOBluetoothDevice>> =
            msg_send![objc2::class!(IOBluetoothDevice), deviceWithAddressString: &*id];
        let device = device.context("The machine isn't paired. Pair it in System Settings first.")?;
        let status: i32 = msg_send![&device, openConnection];
        ensure!(status == 0, "The machine is out of reach. Turn it on and move closer.");
        // Ask which channel the serial port is on. An original Maker uses 5.
        let mut number: u8 = 5;
        let service: Option<Retained<IOBluetoothSDPUUID>> =
            msg_send![objc2::class!(IOBluetoothSDPUUID), uuid16: SERIAL_PORT as u16];
        let record: Option<Retained<AnyObject>> = msg_send![&device, getServiceRecordForUUID: service.as_deref()];
        if let Some(record) = record {
            let mut found = 0u8;
            let status: i32 = msg_send![&record, getRFCOMMChannelID: &mut found];
            if status == 0 && found != 0 { number = found; }
        }
        let delegate: Retained<Delegate> = msg_send![Delegate::alloc(), init];
        let mut channel: *mut IOBluetoothRFCOMMChannel = std::ptr::null_mut();
        let status: i32 = msg_send![&device, openRFCOMMChannelSync: &mut channel, withChannelID: number, delegate: &*delegate];
        ensure!(status == 0 && !channel.is_null(), "The machine is in use by another app, or needs a restart.");
        let mut out = std::io::stdout();
        out.write_all(&[OPEN])?;
        out.flush()?;

        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || {
            let mut buffer = [0; 512];
            while let Ok(n @ 1..) = std::io::stdin().read(&mut buffer) {
                if tx.send(buffer[..n].to_vec()).is_err() { return; }
            }
        });
        let mtu: u16 = msg_send![channel, getMTU];
        while !CLOSED.load(Ordering::SeqCst) {
            turn(0.01);
            match rx.try_recv() {
                Ok(mut bytes) => for part in bytes.chunks_mut(usize::from(mtu.max(1))) {
                    let status: i32 = msg_send![channel, writeSync: part.as_mut_ptr().cast::<c_void>(), length: part.len() as u16];
                    ensure!(status == 0, "Lost the Bluetooth connection");
                },
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => break,
            }
        }
        let _: i32 = msg_send![channel, closeChannel];
        turn(0.2);
    }
    Ok(())
}
