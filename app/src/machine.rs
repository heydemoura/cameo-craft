//! Machine link: a worker thread that owns the BLE cutter (`cameo5a` core).
//! Every byte still goes through the core's allowlist.

use cameo5a::ble::{Cancel, Cancelled, Cutter, Progress};
use cameo5a::job::{self, Contour, Settings};
use cameo5a::protocol::{Esc, Status, parse_numbers, tool_name};
use craft::egui::Context;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::time::Duration;
use tokio::sync::mpsc as tmpsc;

/// What the worker reports.
pub enum Event {
    Connecting,
    Connected { model: String, holders: Vec<i64>, cancel: Cancel },
    Disconnected(Option<String>),
    Status(Status),
    Progress { done: usize, total: usize },
    Paused(bool),
    JobDone(Result<(), String>),
    Note(String),
}

/// What the UI asks for.
pub enum Cmd {
    Connect,
    Disconnect,
    Stop,
    Cut { contours: Vec<Contour>, settings: Settings },
}

/// The UI's side of the worker.
pub struct Link {
    tx: tmpsc::UnboundedSender<Cmd>,
    rx: mpsc::Receiver<Event>,
    /// Set while connected: Stop flips it so a running job aborts at once.
    cancel: Option<Cancel>,
}

impl Link {
    pub fn spawn(ctx: Context) -> Link {
        let (tx, cmd_rx) = tmpsc::unbounded_channel();
        let (ev_tx, rx) = mpsc::channel();
        std::thread::spawn(move || worker(cmd_rx, ev_tx, ctx));
        Link { tx, rx, cancel: None }
    }

    pub fn send(&self, cmd: Cmd) {
        let _ = self.tx.send(cmd);
    }

    /// Aborts a running job (the worker then sends stop) or stops an idle machine.
    pub fn stop(&self, cutting: bool) {
        match (&self.cancel, cutting) {
            (Some(c), true) => c.store(true, Ordering::SeqCst),
            _ => self.send(Cmd::Stop),
        }
    }

    /// Everything that arrived since the last call.
    pub fn drain(&mut self) -> Vec<Event> {
        let events: Vec<Event> = self.rx.try_iter().collect();
        for e in &events {
            match e {
                Event::Connected { cancel, .. } => self.cancel = Some(cancel.clone()),
                Event::Disconnected(_) => self.cancel = None,
                _ => {}
            }
        }
        events
    }
}

fn worker(mut rx: tmpsc::UnboundedReceiver<Cmd>, tx: mpsc::Sender<Event>, ctx: Context) {
    let send = move |e: Event| {
        let _ = tx.send(e);
        ctx.request_repaint();
    };
    let Ok(rt) = tokio::runtime::Runtime::new() else {
        send(Event::Note("Couldn't start the Bluetooth worker".into()));
        return;
    };
    rt.block_on(async move {
        let mut cutter: Option<Cutter> = None;
        let mut tick = tokio::time::interval(Duration::from_secs(2));
        loop {
            tokio::select! {
                cmd = rx.recv() => {
                    let Some(cmd) = cmd else { break };
                    match cmd {
                        Cmd::Connect => {
                            send(Event::Connecting);
                            match connect().await {
                                Ok((c, model, holders)) => {
                                    send(Event::Connected { model, holders, cancel: c.cancel.clone() });
                                    cutter = Some(c);
                                    tick.reset_immediately();
                                }
                                Err(e) => send(Event::Disconnected(Some(format!("Couldn't connect: {e:#}")))),
                            }
                        }
                        Cmd::Disconnect => {
                            if let Some(c) = cutter.take() { let _ = c.disconnect().await; }
                            send(Event::Disconnected(None));
                        }
                        Cmd::Stop => if let Some(c) = cutter.as_mut() {
                            match c.stop().await {
                                Ok(()) => send(Event::Note("Stop sent".into())),
                                Err(e) => send(Event::Note(format!("Stop failed: {e:#}"))),
                            }
                        },
                        Cmd::Cut { contours, settings } => {
                            let Some(c) = cutter.as_mut() else {
                                send(Event::JobDone(Err("Not connected".into())));
                                continue;
                            };
                            let r = match job::build(&settings, &contours) {
                                Ok(j) => {
                                    let s2 = send.clone();
                                    c.run_job(&j, settings.mat, &mut move |p| s2(match p {
                                        Progress::Batch { done, total } => Event::Progress { done, total },
                                        Progress::Paused => Event::Paused(true),
                                        Progress::Resumed => Event::Paused(false),
                                    })).await.map_err(|e| if e.is::<Cancelled>() { "Stopped".to_string() } else { format!("{e:#}") })
                                }
                                Err(e) => Err(format!("{e:#}")),
                            };
                            c.cancel.store(false, Ordering::SeqCst);
                            send(Event::JobDone(r));
                            tick.reset_immediately();
                        }
                    }
                }
                _ = tick.tick() => if let Some(c) = cutter.as_mut() {
                    let r = c.status().await;
                    if c.verbose { eprintln!("status poll: {r:?}"); }
                    match r {
                        Ok(s) => send(Event::Status(s)),
                        Err(e) => {
                            // Idle only (a cut holds the worker), so it is safe to
                            // reconnect: nothing is resumed, the user sends again.
                            if let Some(c) = cutter.take() { let _ = c.disconnect().await; }
                            send(Event::Connecting);
                            send(Event::Note("The machine dropped the link: reconnecting…".into()));
                            let mut again = None;
                            for _ in 0..3 {
                                tokio::time::sleep(Duration::from_secs(2)).await;
                                if let Ok(ok) = connect().await {
                                    again = Some(ok);
                                    break;
                                }
                            }
                            match again {
                                Some((c, model, holders)) => {
                                    send(Event::Connected { model, holders, cancel: c.cancel.clone() });
                                    send(Event::Note("Reconnected after the link dropped".into()));
                                    cutter = Some(c);
                                    tick.reset_immediately();
                                }
                                None => send(Event::Disconnected(Some(format!("Lost the machine: {e:#}")))),
                            }
                        }
                    }
                }
            }
        }
    });
}

async fn connect() -> anyhow::Result<(Cutter, String, Vec<i64>)> {
    let mut c = Cutter::connect(None, 10, std::env::var_os("CAMEO_VERBOSE").is_some()).await?;
    let model = String::from_utf8_lossy(&c.query("FG").await?).trim_end_matches('\x03').trim().to_string();
    let holders = parse_numbers(&c.esc_query(Esc::Tool).await?);
    Ok((c, model, holders))
}

pub fn holder_name(holders: &[i64]) -> &'static str {
    tool_name(holders.first().copied().unwrap_or(0))
}
