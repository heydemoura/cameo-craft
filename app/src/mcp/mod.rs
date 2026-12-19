//! A local MCP connection belongs to the design the user chose to share.
mod local;
mod panel;
mod protocol;
mod tools;

pub(crate) use local::bridge;

use crate::doc::{Kind, Shape};
use crate::{Studio, Tool, egui};
use serde_json::Value;
use std::collections::VecDeque;
use std::io::{self, BufReader, BufWriter};
use std::net::{Shutdown, TcpStream};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};

type Reply = Result<Value, String>;
enum Event {
    Connected(String),
    Picture(u64, Sender<Result<(Shape, u64), String>>),
    Call(Result<tools::Request, String>, Option<u64>, Sender<Reply>),
}

struct Connection {
    socket: TcpStream,
    events: Receiver<Event>,
    name: Option<String>,
}

impl Drop for Connection {
    fn drop(&mut self) {
        let _ = self.socket.shutdown(Shutdown::Both);
    }
}

impl Connection {
    fn start(socket: TcpStream, key: [u8; 32], ctx: egui::Context) -> io::Result<Self> {
        let stream = socket.try_clone()?;
        let (tx, events) = mpsc::channel();
        std::thread::Builder::new().name("cameo-mcp".into()).spawn(move || {
            if local::authenticate(&stream, key).is_err() {
                drop(tx);
                ctx.request_repaint();
                return;
            }
            // One in-flight call at a time. Large images never decode on the UI thread.
            let _ = protocol::serve(
                BufReader::new(&stream),
                BufWriter::new(&stream),
                |name| {
                    let _ = tx.send(Event::Connected(name));
                    ctx.request_repaint();
                },
                |name, args| {
                    let (request, revision) = if name == "trace_image" && args.get("picture_id").is_some() {
                        // Hand the worker a cheap snapshot (pixels are Arc-backed). Refuse to
                        // commit a stale outline if the user edited the page while tracing.
                        let id = args["picture_id"]
                            .as_u64()
                            .ok_or("Expected a picture_id from get_document")?;
                        let (reply, answer) = mpsc::channel();
                        tx.send(Event::Picture(id, reply)).map_err(|_| "Design closed")?;
                        ctx.request_repaint();
                        let (source, rev) = answer.recv().map_err(|_| "Agent access ended")??;
                        (tools::prepare_picture(args, source), Some(rev))
                    } else {
                        (tools::prepare(name, args), None)
                    };
                    let (reply, answer) = mpsc::channel();
                    tx.send(Event::Call(request, revision, reply))
                        .map_err(|_| "Design closed")?;
                    ctx.request_repaint();
                    answer.recv().map_err(|_| "Agent access ended")?
                },
            );
            drop(tx);
            ctx.request_repaint();
        })?;
        Ok(Self {
            socket,
            events,
            name: None,
        })
    }
}

#[derive(Default)]
pub(crate) struct Agents {
    endpoint: Option<local::Endpoint>,
    connection: Option<Connection>,
    paused: bool,
    problem: Option<String>,
    clipboard: Option<craft::platform::clipboard::Clipboard>,
    recent: VecDeque<String>,
}

impl Agents {
    pub(crate) fn enabled(&self) -> bool {
        self.endpoint.is_some()
    }

    pub(crate) fn status(&self) -> &'static str {
        if self.paused {
            "MCP paused"
        } else if self.client().is_some() {
            "MCP connected"
        } else {
            "MCP waiting"
        }
    }

    fn client(&self) -> Option<&str> {
        self.connection.as_ref()?.name.as_deref()
    }

    fn record(&mut self, message: String) {
        self.recent.push_front(message);
        self.recent.truncate(5);
    }

    fn next(&mut self, ctx: &egui::Context) -> io::Result<Option<Event>> {
        let Some(endpoint) = &self.endpoint else {
            return Ok(None);
        };
        if let Some(connection) = &self.connection {
            match connection.events.try_recv() {
                Ok(event) => return Ok(Some(event)),
                Err(TryRecvError::Empty) => {
                    // Refuse a second client promptly, even if the first remains idle.
                    drop(endpoint.accept()?);
                    return Ok(None);
                }
                Err(TryRecvError::Disconnected) => {
                    let connected = connection.name.is_some();
                    self.connection = None;
                    if connected {
                        self.record("Agent disconnected".into());
                    }
                    ctx.request_repaint();
                    return Ok(None);
                }
            }
        }
        if let Some((socket, key)) = endpoint.accept()? {
            self.connection = Some(Connection::start(socket, key, ctx.clone())?);
        }
        Ok(None)
    }
}

impl Studio {
    pub(super) fn agent_events(&mut self, ctx: &egui::Context) {
        loop {
            match self.agents.next(ctx) {
                Ok(None) => return,
                Err(e) => {
                    self.agents = Agents {
                        problem: Some(e.to_string()),
                        ..Default::default()
                    };
                    return;
                }
                Ok(Some(Event::Connected(client))) => {
                    self.agents.record(format!("Connected to {client}"));
                    self.agents.connection.as_mut().unwrap().name = Some(client);
                }
                Ok(Some(Event::Picture(id, reply))) => {
                    let result = self.agent_ready(ctx).and_then(|_| {
                        let shape = self
                            .doc
                            .shapes
                            .iter()
                            .find(|s| s.id == id && matches!(s.kind, Kind::Picture(_)))
                            .ok_or("Choose the id of a placed picture from get_document")?;
                        Ok((shape.clone(), self.doc.revision))
                    });
                    let _ = reply.send(result);
                    return;
                }
                Ok(Some(Event::Call(request, revision, reply))) => {
                    let result = request.and_then(|request| self.apply_agent(request, revision, ctx));
                    if let Err(reason) = &result {
                        self.agents.record(format!("Skipped · {reason}"));
                    }
                    let _ = reply.send(result);
                    return;
                }
            }
        }
    }

    fn agent_ready(&self, ctx: &egui::Context) -> Result<(), String> {
        if self.agents.paused {
            return Err("Access paused. Resume in AI agents.".into());
        }
        if self.preview || self.cutting || self.confirm.is_some() || self.mark_read.is_some() {
            return Err("Return to Design before using agent tools.".into());
        }
        if self.file_busy()
            || self.files.close
            || self.prompt_pending()
            || !self.dialogs_host.is_empty()
            || self.print_job.is_some()
            || ctx.input(|i| i.pointer.any_down())
        {
            return Err("Finish the current interaction and try again.".into());
        }
        Ok(())
    }

    fn apply_agent(&mut self, request: tools::Request, revision: Option<u64>, ctx: &egui::Context) -> Reply {
        self.agent_ready(ctx)?;
        if revision.is_some_and(|r| r != self.doc.revision) {
            return Err("Design changed while tracing. Read the page again and retry.".into());
        }
        let result = tools::apply(request, &mut self.doc, self.paper.area())?;
        let message = if let Some(added) = result["added"].as_array() {
            self.view.cancel_gesture();
            self.choose_tool(Tool::Select);
            self.rep.armed = false;
            self.rep_key = None;
            let change = if added[0]["type"] == "trace" {
                let count = added[0]["contours"].as_u64().unwrap_or(0);
                let unit = if count == 1 { "contour" } else { "contours" };
                format!(
                    "{} · {count} {unit}",
                    added[0]["name"].as_str().unwrap_or("Image trace")
                )
            } else if added.len() == 1 {
                format!("Drew {}", added[0]["name"].as_str().unwrap_or("one shape"))
            } else {
                format!("Drew {} shapes", added.len())
            };
            self.note = format!("MCP · {change}");
            change
        } else {
            "Read the design".to_string()
        };
        self.agents.record(message);
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn paused_busy_and_stale_requests_cannot_change_the_design() {
        let mut s = Studio::new();
        let ctx = egui::Context::default();
        let add = || {
            tools::prepare(
                "draw_shapes",
                json!({"shapes":[{"type":"ellipse","x":1,"y":2,"width":3,"height":4}]}),
            )
            .unwrap()
        };
        s.agents.paused = true;
        assert!(s.apply_agent(add(), None, &ctx).is_err());
        assert!(
            s.apply_agent(tools::Request::Document { offset: 0 }, None, &ctx)
                .is_err()
        );
        s.agents.paused = false;
        s.set_preview(true);
        assert!(s.apply_agent(add(), None, &ctx).is_err());
        s.set_preview(false);
        s.cutting = true;
        assert!(s.apply_agent(add(), None, &ctx).is_err());
        s.cutting = false;
        s.ask = Some(crate::Ask::SaveProject);
        assert!(s.apply_agent(add(), None, &ctx).is_err());
        s.ask = None;
        assert!(s.apply_agent(add(), Some(s.doc.revision + 1), &ctx).is_err());
        assert!(s.doc.shapes.is_empty() && !s.modified() && !s.doc.can_undo());
        assert!(s.apply_agent(add(), None, &ctx).is_ok());
        assert!(s.modified());
        s.doc.undo();
        assert!(!s.modified());
        s.new_project();
        assert!(s.agents.recent.is_empty());
    }
}
