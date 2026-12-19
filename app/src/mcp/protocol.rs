//! Newline-delimited JSON-RPC for local MCP clients. No application logging on stdout.
//! Legacy clients initialize once. Since 2026-07-28, requests carry their own version.
use serde_json::{Value, json};
use std::io::{self, BufRead, Read, Write};

const MAX_LINE: usize = 12 * 1024 * 1024;
const MODERN: &str = "2026-07-28";
const LEGACY: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const VERSION_KEY: &str = "io.modelcontextprotocol/protocolVersion";
const CLIENT_KEY: &str = "io.modelcontextprotocol/clientInfo";
const INSTRUCTIONS: &str = "Use get_document for the current page. Draw and trace in millimetres from the top left. Each edit is undoable. Machine control is unavailable.";

enum Handshake {
    New,
    Waiting { name: String, version: &'static str },
    Ready(&'static str),
}

struct Session<F> {
    legacy: Handshake,
    // The desktop shows a single connection for this stdio transport.
    connected: Option<F>,
}

fn client_name(info: &Value) -> String {
    let name: String = info["name"]
        .as_str()
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_alphanumeric() || " ._-()".contains(*c))
        .take(40)
        .collect();
    if name.trim().is_empty() {
        "MCP client".into()
    } else {
        name.trim().to_owned()
    }
}

fn server_info() -> Value {
    json!({"name":"cameo-craft", "title":"Cameo Craft", "version":env!("CARGO_PKG_VERSION")})
}

fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0", "id":id, "error":{"code":code,"message":message}})
}

impl<F: FnMut(String)> Session<F> {
    fn handle(
        &mut self,
        mut msg: Value,
        invoke: &mut impl FnMut(&str, Value) -> Result<Value, String>,
    ) -> Option<Value> {
        let params = msg.get_mut("params").map(Value::take);
        let Some(method) = msg["method"].as_str().filter(|_| msg["jsonrpc"] == "2.0") else {
            return Some(error(&Value::Null, -32600, "Invalid request"));
        };
        // A notification never invokes a tool, and never receives a response.
        let Some(id) = msg.get("id") else {
            if method == "notifications/initialized"
                && let Handshake::Waiting { name, version } = &mut self.legacy
            {
                if let Some(mut connected) = self.connected.take() {
                    connected(std::mem::take(name));
                }
                self.legacy = Handshake::Ready(version);
            }
            return None;
        };
        if !(id.is_string() || id.is_i64() || id.is_u64()) {
            return Some(error(&Value::Null, -32600, "Invalid request id"));
        }
        let mut params = params.unwrap_or_else(|| json!({}));
        let invalid = |reason| Some(error(id, -32602, reason));
        if !params.is_object() {
            return invalid("Expected an object for params");
        }
        let metadata = &params["_meta"];
        let modern = metadata.get(VERSION_KEY);
        if let Some(requested) = modern {
            if requested != MODERN {
                let mut response = error(id, -32022, "Unsupported protocol version");
                response["error"]["data"] = json!({"requested":requested,"supported":[MODERN]});
                return Some(response);
            }
            if let Some(mut connected) = self.connected.take() {
                connected(client_name(&metadata[CLIENT_KEY]));
            }
        }
        let modern = modern.is_some();
        let mut result = match method {
            "ping" => json!({}),
            "server/discover" if modern => json!({
                "supportedVersions":[MODERN],
                "capabilities":{"tools":{}},
                "_meta":{"io.modelcontextprotocol/serverInfo":server_info()},
                "instructions":INSTRUCTIONS
            }),
            "initialize" if !modern => {
                if !matches!(self.legacy, Handshake::New) {
                    return Some(error(id, -32600, "Already initialized"));
                }
                let Some(requested) = params["protocolVersion"].as_str() else {
                    return invalid("Missing protocolVersion");
                };
                let version = LEGACY
                    .into_iter()
                    .find(|v| *v == requested)
                    .unwrap_or(LEGACY[0]);
                self.legacy = Handshake::Waiting {
                    name: client_name(&params["clientInfo"]),
                    version,
                };
                json!({
                    "protocolVersion":version, "serverInfo":server_info(),
                    "capabilities":{"tools":{}}, "instructions":INSTRUCTIONS
                })
            }
            "tools/list" | "tools/call"
                if !modern && !matches!(self.legacy, Handshake::Ready(_)) =>
            {
                return Some(error(
                    id,
                    -32600,
                    "Complete the MCP initialization handshake first",
                ));
            }
            "tools/list" => json!({"tools":super::tools::list()}),
            "tools/call" => {
                // Move the arguments, which may include a multi-megabyte image.
                let arguments = params
                    .get_mut("arguments")
                    .map(Value::take)
                    .unwrap_or_else(|| json!({}));
                if !arguments.is_object() {
                    return invalid("Expected an object for arguments");
                }
                let Some(name) = params["name"].as_str() else {
                    return invalid("Missing tool name");
                };
                if !super::tools::list().iter().any(|tool| tool["name"] == name) {
                    return invalid("Unknown tool");
                }
                match invoke(name, arguments) {
                    Ok(value) => {
                        let mut result = json!({"content":[{"type":"text","text":value.to_string()}], "isError":false});
                        if value.is_object()
                            && (modern
                                || matches!(
                                    self.legacy,
                                    Handshake::Ready("2025-06-18" | "2025-11-25")
                                ))
                        {
                            result["structuredContent"] = value;
                        }
                        result
                    }
                    Err(reason) => {
                        json!({"isError":true, "content":[{"type":"text", "text":reason}]})
                    }
                }
            }
            _ => return Some(error(id, -32601, "Method not found")),
        };
        if modern {
            result["resultType"] = json!("complete");
        }
        Some(json!({"jsonrpc":"2.0", "id":id, "result":result}))
    }
}

pub(crate) fn serve(
    mut reader: impl BufRead,
    mut writer: impl Write,
    on_connected: impl FnMut(String),
    mut invoke: impl FnMut(&str, Value) -> Result<Value, String>,
) -> io::Result<()> {
    let mut session = Session {
        legacy: Handshake::New,
        connected: Some(on_connected),
    };
    let mut frame = Vec::new();
    loop {
        frame.clear();
        let n = (&mut reader)
            .take(MAX_LINE as u64 + 1)
            .read_until(b'\n', &mut frame)?;
        if n == 0 {
            return Ok(());
        }
        let reply = if n > MAX_LINE && frame.last() != Some(&b'\n') {
            // Drain only the rest of this line. A valid request may follow it.
            reader.skip_until(b'\n')?;
            Some(error(&Value::Null, -32600, "MCP message exceeds 12 MiB"))
        } else {
            match serde_json::from_slice(&frame) {
                Ok(msg) => session.handle(msg, &mut invoke),
                Err(_) => Some(error(&Value::Null, -32700, "Invalid JSON")),
            }
        };
        if let Some(reply) = reply {
            serde_json::to_writer(&mut writer, &reply)?;
            writer.write_all(b"\n")?;
            writer.flush()?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exchange(input: &[u8]) -> (Vec<Value>, Vec<String>, Vec<(String, Value)>) {
        let (mut out, mut names, mut calls) = (Vec::new(), Vec::new(), Vec::new());
        serve(
            input,
            &mut out,
            |name| names.push(name),
            |name, args| {
                calls.push((name.to_string(), args));
                if name == "get_document" {
                    Ok(json!({"objects":[]}))
                } else {
                    Err("Invalid shape".into())
                }
            },
        )
        .unwrap();
        let responses = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|s| serde_json::from_str(s).unwrap())
            .collect();
        (responses, names, calls)
    }

    #[test]
    fn legacy_client_initializes_once_and_receives_typed_results() {
        let (r, names, calls) = exchange(br#"{"jsonrpc":"2.0","id":0,"method":"tools/list"}
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","clientInfo":{"name":"Studio\nClient"},"capabilities":{}}}
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"draw_shapes"}}
{"jsonrpc":"2.0","method":"notifications/initialized"}
{"jsonrpc":"2.0","method":"notifications/initialized"}
{"jsonrpc":"2.0","method":"tools/call","params":{"name":"draw_shapes"}}
{"jsonrpc":"2.0","id":"tools","method":"tools/list"}
{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"get_document"}}
{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"draw_shapes","arguments":{"shapes":[]}}}
{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"send_to_cutter"}}
"#);
        assert_eq!(names, ["StudioClient"]);
        assert_eq!(
            calls,
            [
                ("get_document".into(), json!({})),
                ("draw_shapes".into(), json!({"shapes":[]}))
            ]
        );
        assert_eq!(r.len(), 7);
        assert!(r[0]["error"].is_object());
        assert_eq!(r[1]["result"]["protocolVersion"], "2025-06-18");
        assert!(r[2]["error"].is_object());
        assert_eq!(r[3]["id"], "tools");
        assert_eq!(r[3]["result"]["tools"], json!(super::super::tools::list()));
        assert_eq!(r[4]["result"]["structuredContent"], json!({"objects":[]}));
        assert_eq!(r[5]["result"]["isError"], true);
        assert_eq!(r[6]["error"]["code"], -32602);
    }

    #[test]
    fn modern_clients_supply_version_per_request() {
        let (r, names, calls) = exchange(br#"{"jsonrpc":"2.0","id":0,"method":"server/discover","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientInfo":{"name":"Test"},"io.modelcontextprotocol/clientCapabilities":{}}}}
{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"get_document"}}
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"get_document","_meta":{"io.modelcontextprotocol/protocolVersion":"2099-01-01"}}}
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"get_document","_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28"}}}
"#);
        assert_eq!(names, ["Test"]);
        assert_eq!(calls.len(), 1);
        assert_eq!(r[0]["result"]["supportedVersions"], json!([MODERN]));
        assert!(r[1]["error"].is_object());
        assert_eq!(r[2]["error"]["code"], -32022);
        assert_eq!(r[3]["result"]["resultType"], "complete");
    }

    #[test]
    fn malformed_and_oversized_messages_preserve_the_next_frame() {
        let mut input = vec![b'x'; MAX_LINE + 1];
        input.extend_from_slice(
            br#"{"jsonrpc":"2.0","method":"ping","id":1}
{
{}
{"jsonrpc":"2.0","id":2,"method":"ping"}
{"jsonrpc":"2.0","id":3,"method":"unknown"}
{"jsonrpc":"2.0","id":4,"method":"initialize","params":{"protocolVersion":"future"}}
"#,
        );
        let (r, names, calls) = exchange(&input);
        assert!(names.is_empty() && calls.is_empty());
        assert_eq!(r.len(), 6);
        assert_eq!(r[0]["error"]["code"], -32600);
        assert_eq!(r[1]["error"]["code"], -32700);
        assert_eq!(r[2]["error"]["code"], -32600);
        assert_eq!(r[3]["result"], json!({}));
        assert_eq!(r[4]["error"]["code"], -32601);
        assert_eq!(r[5]["result"]["protocolVersion"], LEGACY[0]);
    }
}
