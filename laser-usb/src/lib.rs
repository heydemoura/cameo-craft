//! Explicit, per-window Falcon A1 connections. Discovery never opens a port.
//! Hardware motion requires the `motion` feature, a matching live profile,
//! and separate operator qualification on every connection. The simulator
//! runs the same protocol and job validator without opening a device.
#![forbid(unsafe_code)]

mod profile;
mod program;
mod simulator;
mod worker;

use serialport::SerialPortType;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, SyncSender},
};
use std::time::Duration;

type Result<T> = std::result::Result<T, String>;

/// Display before allowing an operator to qualify a connected device.
pub const QUALIFICATION: &str = "I verified this standard A1 10 W, firmware and work origin, homed position, limits, closed interlocks, extraction, air assist and emergency stop. I tested hold, resume and reset with the beam off. I will supervise all motion.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Port {
    pub name: String,
    pub label: String,
    identity: serialport::UsbPortInfo,
}

/// Return USB serial candidates only. VID/PID alone cannot identify a laser.
pub fn ports() -> Result<Vec<Port>> {
    #[cfg(target_os = "linux")]
    std::fs::read_dir("/sys/class/tty")
        .map_err(|e| format!("Cannot inspect USB serial devices. {e}"))?;
    let mut ports: Vec<_> = serialport::available_ports()
        .map_err(|error| format!("Cannot list serial ports. {error}"))?
        .into_iter()
        .filter_map(|info| {
            let SerialPortType::UsbPort(identity) = info.port_type else {
                return None;
            };
            let name = info.port_name;
            let product = identity.product.as_deref().unwrap_or("USB serial");
            let label = format!(
                "{name} · {product} ({:04X}:{:04X})",
                identity.vid, identity.pid
            );
            Some(Port {
                name,
                label,
                identity,
            })
        })
        .collect();
    ports.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(ports)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Connecting,
    Diagnostics,
    Ready,
    Streaming,
    Pausing,
    Paused,
    Draining,
    Complete,
    Fault,
    Stopped,
}

#[derive(Debug, Clone)]
pub struct Status {
    pub phase: Phase,
    pub simulated: bool,
    pub message: String,
    /// Bounded diagnostic transcript with device IDs omitted.
    pub details: Vec<String>,
    pub can_qualify: bool,
    /// Progress in program lines, excluding status queries and diagnostics.
    pub sent: usize,
    pub acknowledged: usize,
    pub total: usize,
    /// Last reported machine position, in mm.
    pub position: Option<(f64, f64)>,
}

impl Status {
    fn transition(&mut self, phase: Phase, message: impl Into<String>) {
        self.phase = phase;
        self.message = message.into();
        self.can_qualify = false;
    }
}

enum Command {
    Qualify,
    Start(Vec<u8>),
    Jog(f64, f64),
    Pause,
    Resume,
}

struct Shared {
    state: Mutex<Status>,
    stop: AtomicBool,
}

impl Shared {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    fn update(&self, f: impl FnOnce(&mut Status)) {
        let mut state = self.state.lock().unwrap();
        if !self.stopped() {
            f(&mut state);
        }
    }
}

/// Drop closes the connection and discards the job. No session is restored
/// on reconnect. A disconnected device can still execute buffered motion.
pub struct Session {
    shared: Arc<Shared>,
    tx: SyncSender<Command>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl Session {
    /// Opening a serial port can pulse DTR. Require user selection first.
    pub fn connect(port: Port) -> Result<Self> {
        Self::spawn(false, move || {
            if !ports()?.contains(&port) {
                return Err("The USB device changed. Refresh and select the port again.".into());
            }
            // The crate uses exclusive access by default (including a file
            // lock on Unix). Never retry a busy port in shared mode.
            serialport::new(&port.name, 115_200)
                .data_bits(serialport::DataBits::Eight)
                .parity(serialport::Parity::None)
                .stop_bits(serialport::StopBits::One)
                .flow_control(serialport::FlowControl::None)
                .preserve_dtr_on_open()
                .timeout(Duration::from_millis(20))
                .open()
                .map_err(|e| format!("Cannot open {} exclusively. {e}", port.name))
        })
    }

    pub fn simulator() -> Self {
        Self::spawn(true, || Ok(simulator::Simulator::default()))
            .expect("cannot create simulator worker")
    }

    fn spawn<T, F>(simulated: bool, open: F) -> Result<Self>
    where
        T: std::io::Read + std::io::Write,
        F: FnOnce() -> Result<T> + Send + 'static,
    {
        let shared = Arc::new(Shared {
            state: Mutex::new(Status {
                phase: Phase::Connecting,
                simulated,
                message: "Reading A1 diagnostics…".into(),
                details: vec![],
                can_qualify: false,
                sent: 0,
                acknowledged: 0,
                total: 0,
                position: None,
            }),
            stop: AtomicBool::new(false),
        });
        let (tx, rx) = mpsc::sync_channel(1);
        let thread = Arc::clone(&shared);
        let worker = std::thread::Builder::new()
            .name("falcon-serial".into())
            .spawn(move || {
                if thread.stopped() {
                    return;
                }
                let outcome = open().and_then(|port| worker::run(port, &thread, rx, simulated));
                if let Err(error) = outcome {
                    thread.update(|s| s.transition(Phase::Fault, error));
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            shared,
            tx,
            worker: Some(worker),
        })
    }

    /// Cheap phase check for disabling edits while the controller is busy.
    pub fn phase(&self) -> Phase {
        self.shared.state.lock().unwrap().phase
    }

    pub fn status(&self) -> Status {
        self.shared.state.lock().unwrap().clone()
    }

    /// Requires fresh, local operator confirmation of [QUALIFICATION].
    /// This is never available from a document or from the diagnostics build.
    pub fn qualify(&self) -> Result<()> {
        self.command(Command::Qualify)
    }

    /// Only a complete reviewed program from the Falcon emitter is accepted.
    pub fn start(&self, program: Vec<u8>) -> Result<()> {
        self.command(Command::Start(program))
    }

    /// Relative move in machine mm, converted into a disarmed absolute move.
    pub fn jog(&self, dx: f64, dy: f64) -> Result<()> {
        if !(0.001..=10.).contains(&dx.hypot(dy)) {
            return Err("Choose a jog between 0.001 and 10 mm.".into());
        }
        self.command(Command::Jog(dx, dy))
    }

    pub fn pause(&self) -> Result<()> {
        self.command(Command::Pause)
    }

    pub fn resume(&self) -> Result<()> {
        self.command(Command::Resume)
    }

    fn command(&self, command: Command) -> Result<()> {
        use Phase::*;
        let mut s = self.shared.state.lock().unwrap();
        let (phase, info) = match (&command, s.phase) {
            (Command::Qualify, Diagnostics) if s.can_qualify && cfg!(feature = "motion") => {
                (Connecting, "Rechecking the controller…")
            }
            (Command::Start(_) | Command::Jog(..), Ready | Complete) => {
                (Connecting, "Checking position and program…")
            }
            (Command::Pause, Streaming) => (Pausing, "Waiting for confirmed hold…"),
            (Command::Resume, Paused) => (Pausing, "Rechecking hold before resume…"),
            _ => return Err("This action is unavailable in the current controller state.".into()),
        };
        self.tx
            .try_send(command)
            .map_err(|_| "The serial worker is unavailable.".to_string())?;
        s.transition(phase, info);
        Ok(())
    }

    /// Interrupt independently of the job channel. Confirmation of a physical
    /// stop is not implied by cancellation or by a successful serial write.
    pub fn stop(&self) -> Result<()> {
        self.shared.stop.store(true, Ordering::Release);
        let mut s = self.shared.state.lock().unwrap();
        let message = if s.simulated {
            "Simulation stopped."
        } else {
            "Stop requested. Motion unknown. Check the machine and use its emergency stop if needed."
        };
        s.transition(Phase::Stopped, message);
        Ok(())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.stop();
        // Do not let process shutdown race the final abort or port close.
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests;
