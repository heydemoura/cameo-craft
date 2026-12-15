//! Machine link: the BLE worker driving the `cameo5a` core from the UI.

use cameo5a::ble::{Cutter, Progress as BleProgress};
use cameo5a::protocol::{parse_numbers, tool_name, Status};
use cameo5a::job::{self, Mat, Settings as JobSettings};
use std::sync::mpsc;
use std::time::Duration;
use tokio::sync::mpsc as tmosc;

/// What the worker reports to the UI.
pub enum Event {
    Connected { model: String, holder1: String },
    Disconnected,
    Status(Status),
    Position(Vec<i64>),
    Note(String),
    Progress { done: usize, total: usize },
    JobDone(Result<(), String>),
}

/// What the UI asks the worker to do.
pub enum Cmd {
    Connect,
    Disconnect,
    Cut { contours: Vec<Vec<(f64, f64)>>, settings: JobSettings, mat: Mat },
    Stop,
    Refresh,
}

/// The UI's handle on the worker.
pub struct Link {
    pub tx: tmosc::UnboundedSender<Cmd>,
    pub rx: mpsc::Receiver<Event>,
}

/// Runs the worker: owns the BLE cutter for the app's lifetime.
fn worker(mut rx: tmosc::UnboundedReceiver<Cmd>, tx: mpsc::Sender<Event>) {
    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    rt.block_on(async move {
        let mut cutter: Option<Cutter> = None;
        loop {
            let Some(cmd) = rx.recv().await else { break };
            match cmd {
                Cmd::Connect => {
                    let _ = tx.send(Event::Note("Looking for the CAMEO…".into()));
                    match Cutter::connect(None, 10, false).await {
                        Ok(mut c) => {
                            let model = String::from_utf8_lossy(&c.query("FG").await.unwrap_or_default())
                                .trim_end_matches('\x03').trim().to_string();
                            let tools = parse_numbers(&c.esc_query(cameo5a::protocol::Esc::Tool).await.unwrap_or_default());
                            let _ = tx.send(Event::Connected { model: model.clone(), holder1: tool_name(*tools.first().unwrap_or(&0)).into() });
                            match c.status().await {
                                Ok(s) => { let _ = tx.send(Event::Status(s)); }
                                Err(e) => { let _ = tx.send(Event::Note(format!("status read failed: {e:#}"))); }
                            }
                            match c.query("G").await {
                                Ok(g) => { let _ = tx.send(Event::Position(parse_numbers(&g))); }
                                Err(_) => {}
                            }
                            cutter = Some(c);
                        }
                        Err(e) => {
                            let _ = tx.send(Event::Note(format!("connect failed: {e:#}")));
                        }
                    }
                }
                Cmd::Disconnect => {
                    if let Some(c) = cutter.take() { let _ = c.disconnect().await; }
                    let _ = tx.send(Event::Disconnected);
                }
                Cmd::Refresh => {
                    if let Some(c) = cutter.as_mut() {
                        if let Ok(s) = c.status().await { let _ = tx.send(Event::Status(s)); }
                        if let Ok(g) = c.query("G").await { let _ = tx.send(Event::Position(parse_numbers(&g))); }
                    }
                }
                Cmd::Stop => {
                    if let Some(c) = cutter.as_mut() {
                        if let Err(e) = c.stop().await { let _ = tx.send(Event::Note(format!("stop failed: {e:#}"))); }
                    }
                }
                Cmd::Cut { contours, settings, mat } => {
                    let Some(c) = cutter.as_mut() else {
                        let _ = tx.send(Event::JobDone(Err("not connected".into())));
                        continue;
                    };
                    match job::build(&settings, &contours) {
                        Ok(j) => {
                            let mut progress = |p: BleProgress| {
                                if let BleProgress::Batch { done, total } = p {
                                    let _ = tx.send(Event::Progress { done, total });
                                }
                            };
                            let r = c.run_job(&j, mat, &mut progress).await;
                            let _ = tx.send(Event::Status(c.status().await.unwrap_or(Status::Unknown(0))));
                            let _ = tx.send(Event::JobDone(r.map_err(|e| format!("{e:#}"))));
                        }
                        Err(e) => { let _ = tx.send(Event::JobDone(Err(format!("{e:#}")))); }
                    }
                }
            }
        }
    });
}

/// Spawns the worker and returns the UI's link to it.
pub fn link() -> Link {
    let (cmd_tx, cmd_rx) = tmosc::unbounded_channel();
    let (ev_tx, ev_rx) = mpsc::channel();
    std::thread::spawn(move || worker(cmd_rx, ev_tx));
    Link { tx: cmd_tx, rx: ev_rx }
}

/// Polls the event queue for at most `dur`, collecting what arrived.
pub fn drain(link: &Link, dur: Duration) -> Vec<Event> {
    let mut out = vec![];
    let deadline = std::time::Instant::now() + dur;
    loop {
        let now = std::time::Instant::now();
        if now >= deadline { break; }
        match link.rx.recv_timeout(deadline - now) {
            Ok(e) => out.push(e),
            Err(_) => break,
        }
    }
    out
}
