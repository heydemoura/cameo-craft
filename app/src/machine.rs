//! Machine link: a worker thread that owns the BLE cutter (`cameo5a` core).
//! Every byte still goes through the core's allowlist.

use anyhow::{Context as _, ensure};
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
    ReadingMarks,
    MarksRead,
    ScanDone(Result<(), String>),
    JobDone(Result<(), String>),
    Note(String),
}

/// What the UI asks for.
pub enum Cmd {
    Connect,
    Disconnect,
    Stop,
    ReadMarks(job::Registration),
    Cut { contours: Vec<Contour>, settings: Settings, registration: Option<job::Registration> },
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
                Event::Connecting | Event::Disconnected(_) => self.cancel = None,
                _ => {}
            }
        }
        events
    }
}

fn machine_error(e: anyhow::Error) -> String {
    if e.is::<Cancelled>() { "Stopped".to_string() } else { format!("{e:#}") }
}

fn worker(mut rx: tmpsc::UnboundedReceiver<Cmd>, tx: mpsc::Sender<Event>, ctx: Context) {
    let send = move |e: Event| {
        let _ = tx.send(e);
        ctx.request_repaint();
    };
    let Ok(rt) = tokio::runtime::Runtime::new() else {
        send(Event::Disconnected(Some("Couldn't start the Bluetooth worker".into())));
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
                        Cmd::ReadMarks(reg) => {
                            let Some(c) = cutter.as_mut() else {
                                send(Event::ScanDone(Err("Not connected".into())));
                                continue;
                            };
                            send(Event::ReadingMarks);
                            let result = c.read_marks(reg).await.map_err(machine_error);
                            c.cancel.store(false, Ordering::SeqCst);
                            send(Event::ScanDone(result));
                            tick.reset_immediately();
                        }
                        Cmd::Cut { contours, settings, registration } => {
                            let Some(c) = cutter.as_mut() else {
                                send(Event::JobDone(Err("Not connected".into())));
                                continue;
                            };
                            let plan = match registration {
                                Some(reg) => job::build_registered(&settings, &contours, reg),
                                None => job::build(&settings, &contours),
                            };
                            let r = match plan {
                                Ok(j) => {
                                    let s2 = send.clone();
                                    c.run_job(&j, settings.mat, &mut move |p| s2(match p {
                                        Progress::Batch { done, total } => Event::Progress { done, total },
                                        Progress::ReadingMarks => Event::ReadingMarks,
                                        Progress::MarksRead => Event::MarksRead,
                                        Progress::Paused => Event::Paused(true),
                                        Progress::Resumed => Event::Paused(false),
                                    })).await.map_err(machine_error)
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
                            send(Event::Connecting);
                            send(Event::Note("The machine dropped the link. Reconnecting…".into()));
                            if let Some(c) = cutter.take() { let _ = c.disconnect().await; }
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

// Use the peripheral identifier assigned by this Mac. It is only a lookup
// hint. Every connection still has to identify the machine and its tools.
fn remembered_cutter() -> Option<std::path::PathBuf> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    Some(std::path::PathBuf::from(std::env::var_os("HOME")?)
        .join("Library/Application Support/Cameo Craft/last-cutter"))
}

#[cfg(target_os = "macos")]
fn another_instance_running() -> bool {
    // A second copy with the same bundle ID can get a Bluetooth connection
    // but no advertisements or replies. Do not interrupt another document.
    std::process::Command::new("/usr/bin/pgrep")
        .args(["-x", "cameo-craft"])
        .output()
        .is_ok_and(|output| String::from_utf8_lossy(&output.stdout).lines()
            .filter_map(|line| line.parse::<u32>().ok())
            .any(|pid| pid != std::process::id()))
}

async fn connect() -> anyhow::Result<(Cutter, String, Vec<i64>)> {
    let result = connect_and_identify().await;
    #[cfg(target_os = "macos")]
    if result.is_err() && another_instance_running() {
        anyhow::bail!("Save your work, quit extra copies of Cameo Craft and try Connect again.");
    }
    result
}

async fn connect_and_identify() -> anyhow::Result<(Cutter, String, Vec<i64>)> {
    let path = remembered_cutter();
    let hint = path.as_ref().and_then(|p| std::fs::read_to_string(p).ok());
    let verbose = std::env::var_os("CAMEO_VERBOSE").is_some();
    let mut c = Cutter::connect_with_hint(None, 10, verbose, hint.as_deref()).await?;
    match identify(&mut c).await {
        Ok((model, holders)) => {
            #[cfg(target_os = "macos")]
            if let Some(path) = path && let Some(dir) = path.parent() {
                let id = c.identifier();
                if hint.as_deref().map(str::trim) != Some(&id) && std::fs::create_dir_all(dir).is_ok() {
                    let _ = std::fs::write(path, id);
                }
            }
            Ok((c, model, holders))
        }
        Err(e) => {
            // Do not strand a connection when only part of the handshake worked.
            let _ = c.disconnect().await;
            Err(e)
        }
    }
}

async fn identify(c: &mut Cutter) -> anyhow::Result<(String, Vec<i64>)> {
    let reply = c.query("FG").await.context("CAMEO didn't answer. Quit Silhouette Studio and retry")?;
    let model = parse_model(&reply)?;
    let holders = parse_numbers(&c.esc_query(Esc::Tool).await.context("reading the tool holders")?);
    ensure!(!holders.is_empty(), "invalid tool holder reply");
    Ok((model, holders))
}

fn parse_model(reply: &[u8]) -> anyhow::Result<String> {
    let name = std::str::from_utf8(reply)?.trim_end_matches('\x03').trim();
    ensure!(name.to_ascii_uppercase().starts_with("CAMEO"), "unexpected machine identification");
    Ok(name.to_owned())
}

pub fn holder_name(holders: &[i64]) -> &'static str {
    tool_name(holders.first().copied().unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_model_reply_identifies_a_cameo() {
        assert_eq!(parse_model(b"CAMEO 5 ALPHA V1.02    \x03").unwrap(), "CAMEO 5 ALPHA V1.02");
        for other in [b"2\x03".as_slice(), b" 2, 0\x03", b"\x03", b"another device\x03"] {
            assert!(parse_model(other).is_err());
        }
    }

    #[test]
    fn a_reconnect_clears_the_previous_cutters_cancel_handle() {
        let (tx, _cmd_rx) = tmpsc::unbounded_channel();
        let (ev_tx, rx) = mpsc::channel();
        let mut link = Link { tx, rx, cancel: Some(Cancel::default()) };
        ev_tx.send(Event::Connecting).unwrap();
        link.drain();
        assert!(link.cancel.is_none());
    }
}
