use serde_json::{json, Value};
use slicebridge_next_engine::{call, tools, Context};
use std::{
    io::{self, BufRead, Write},
    path::Path,
    process::ExitCode,
};

fn respond(id: Value, result: Value) -> Value {
    json!({"jsonrpc":"2.0", "id":id, "result":result})
}

fn rpc_error(id: Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0", "id":id, "error":{"code":code,"message":message}})
}

const PROTOCOL_VERSION: &str = "2025-03-26";

fn handle_request(ctx: &Context, request: Value) -> Option<Value> {
    let id = request.get("id");
    let valid_id = id.is_some_and(|id| id.is_string() || id.is_number());
    let reply_id = if valid_id {
        id.cloned().unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    // A notification is a valid JSON-RPC envelope without an ID. Invalid
    // envelopes are request errors, not notifications that can be ignored.
    if !request.is_object()
        || request.get("jsonrpc").and_then(Value::as_str) != Some("2.0")
        || request.get("method").and_then(Value::as_str).is_none()
        || (id.is_some() && !valid_id)
    {
        return Some(rpc_error(reply_id, -32600, "Invalid Request"));
    }
    // No notification may dispatch a tool or generate a response.
    if id.is_none() {
        return None;
    }
    let method = request["method"].as_str().unwrap_or_default();
    let params = request.get("params");
    if params.is_some_and(|params| !params.is_object()) {
        return Some(rpc_error(reply_id, -32602, "Invalid params"));
    }
    let reply = match method {
        "initialize" => {
            let Some(params) = params else {
                return Some(rpc_error(reply_id, -32602, "Invalid params"));
            };
            if params["protocolVersion"].as_str().is_none_or(str::is_empty)
                || !params["capabilities"].is_object()
                || params["clientInfo"]["name"]
                    .as_str()
                    .is_none_or(str::is_empty)
                || params["clientInfo"]["version"]
                    .as_str()
                    .is_none_or(str::is_empty)
            {
                return Some(rpc_error(reply_id, -32602, "Invalid initialize params"));
            }
            // This server implements one protocol version. If the client
            // proposes another, advertise the supported version rather than
            // echoing an unsupported version.
            respond(
                reply_id,
                json!({
                    "protocolVersion": PROTOCOL_VERSION, "capabilities":{"tools":{}},
                    "serverInfo":{"name":"slicebridge-next","version":env!("CARGO_PKG_VERSION")}
                }),
            )
        }
        "ping" => respond(reply_id, json!({})),
        "tools/list" => respond(reply_id, json!({"tools":tools()})),
        "tools/call" => {
            let Some(name) = request["params"]["name"]
                .as_str()
                .filter(|name| !name.is_empty())
            else {
                return Some(rpc_error(reply_id, -32602, "Invalid tool name"));
            };
            let arguments = request["params"]
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            if !arguments.is_object() {
                return Some(rpc_error(
                    reply_id,
                    -32602,
                    "Tool arguments must be an object",
                ));
            }
            let (data, is_error) = match call(ctx, name, arguments) {
                Ok(data) => (data, false),
                Err(error) => (json!(error), true),
            };
            respond(
                reply_id,
                json!({"content":[{"type":"text","text":data.to_string()}],"isError":is_error}),
            )
        }
        _ => rpc_error(reply_id, -32601, "Method not found"),
    };
    Some(reply)
}

fn serve_stream(ctx: &Context, mut input: impl BufRead, mut output: impl Write) -> io::Result<()> {
    let mut frame = Vec::new();
    loop {
        frame.clear();
        if input.read_until(b'\n', &mut frame)? == 0 {
            break;
        }
        // A malformed UTF-8 or JSON frame is a protocol parse error, not a
        // transport failure. Keep the session alive at the next line boundary.
        let reply = match std::str::from_utf8(&frame)
            .ok()
            .and_then(|line| serde_json::from_str(line).ok())
        {
            Some(request) => handle_request(ctx, request),
            None => Some(rpc_error(Value::Null, -32700, "Parse error")),
        };
        if let Some(reply) = reply {
            writeln!(output, "{reply}")?;
            output.flush()?;
        }
    }
    Ok(())
}

fn serve(ctx: &Context) -> io::Result<()> {
    serve_stream(ctx, io::stdin().lock(), io::stdout().lock())
}

#[cfg(test)]
mod mcp_stream_tests {
    use super::*;

    #[test]
    fn malformed_frames_do_not_disconnect_or_dispatch() {
        let mut input = Vec::new();
        input.extend_from_slice(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\r\n");
        input.extend_from_slice(b"{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"\xff\"}\n");
        input.extend_from_slice(b"{broken\n");
        input.extend_from_slice(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n");
        input.extend_from_slice(b"{\"jsonrpc\":\"2.0\",\"id\":\"next\",\"method\":\"tools/list\"}");
        let mut output = Vec::new();
        serve_stream(&Context::local(), input.as_slice(), &mut output).unwrap();
        let replies: Vec<Value> = output
            .as_slice()
            .lines()
            .map(|line| serde_json::from_str(&line.unwrap()).unwrap())
            .collect();
        assert_eq!(replies.len(), 4);
        assert_eq!(replies[0], respond(json!(1), json!({})));
        assert_eq!(replies[1], rpc_error(Value::Null, -32700, "Parse error"));
        assert_eq!(replies[2], rpc_error(Value::Null, -32700, "Parse error"));
        assert_eq!(replies[3], respond(json!("next"), json!({"tools": tools()})));
    }
}

// A dash selects stdin rather than a command-line JSON argument. This lets
// Windows callers submit large batch selections without the argv length limit.
fn parse_call_input(input: &str, reader: impl io::Read) -> serde_json::Result<Value> {
    if input == "-" {
        // Windows PowerShell 5.1 writes UTF-8 request files with a BOM.
        // Consume only the initial UTF-8 signature; keep streaming the rest.
        let mut reader = reader;
        let mut prefix = Vec::with_capacity(3);
        io::Read::read_to_end(&mut io::Read::take(&mut reader, 3), &mut prefix)
            .map_err(serde_json::Error::io)?;
        if prefix == [0xef, 0xbb, 0xbf] {
            prefix.clear();
        }
        serde_json::from_reader(io::Read::chain(prefix.as_slice(), reader))
    } else {
        serde_json::from_str(input)
    }
}

// Read the original saved request bytes directly, without PowerShell pipeline
// transcoding or the Windows argument length limit. Reuse the stdin parser.
fn parse_call_file(path: &Path) -> serde_json::Result<Value> {
    let file = std::fs::File::open(path).map_err(serde_json::Error::io)?;
    parse_call_input("-", file)
}

fn execute_call(name: &str, input: serde_json::Result<Value>) -> ExitCode {
    let value = match input {
        Ok(value) => value,
        Err(error) => {
            // Keep transport/input failures machine-readable, just like engine errors.
            // Neither an unreadable file nor invalid JSON reaches the dispatcher.
            let diagnostic = if error.is_io() {
                json!({"code":"input_read_failed","message":error.to_string()})
            } else {
                json!({"code":"invalid_json","message":error.to_string(),
                    "line":error.line(),"column":error.column()})
            };
            eprintln!("{diagnostic}");
            return ExitCode::FAILURE;
        }
    };
    match call(&Context::local(), &name.replace('-', "_"), value) {
        Ok(value) => {
            println!("{value}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{}", json!(error));
            ExitCode::FAILURE
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [command] if command == "--version" => {
            println!(
                "{}",
                json!({
                    "product": "SliceCraft",
                    "package": env!("CARGO_PKG_NAME"),
                    "version": env!("CARGO_PKG_VERSION"),
                    "mcp_protocol_version": PROTOCOL_VERSION,
                    "target_os": std::env::consts::OS,
                    "target_arch": std::env::consts::ARCH
                })
            );
            ExitCode::SUCCESS
        }
        [command] if command == "commands" => {
            println!("{}", json!(tools()));
            ExitCode::SUCCESS
        }
        [command, name] if command == "help" || command == "schema" => {
            let canonical = name.replace('-', "_");
            match tools()
                .into_iter()
                .find(|tool| tool["name"].as_str() == Some(canonical.as_str()))
            {
                Some(tool) => {
                    println!("{tool}");
                    ExitCode::SUCCESS
                }
                None => {
                    eprintln!("{}", json!({"code":"unknown_command","message":name}));
                    ExitCode::FAILURE
                }
            }
        }
        [command, name, input] if command == "call" => {
            execute_call(name, parse_call_input(input, io::stdin().lock()))
        }
        [command, name, flag, path] if command == "call" && flag == "--input-file" => {
            execute_call(name, parse_call_file(Path::new(path)))
        }
        [command, rflag, read, wflag, write]
            if command == "mcp"
                && rflag == "--automation-read-root"
                && wflag == "--automation-write-root" =>
        {
            match Context::confined(Path::new(read), Path::new(write)) {
                Ok(ctx) => match serve(&ctx) {
                    Ok(()) => ExitCode::SUCCESS,
                    Err(error) => {
                        eprintln!("{error}");
                        ExitCode::FAILURE
                    }
                },
                Err(error) => {
                    eprintln!("{}", json!(error));
                    ExitCode::FAILURE
                }
            }
        }
        _ => {
            eprintln!("Usage: slicebridge-next-cli --version | commands | help <id> | call <id> <json|-> | call <id> --input-file <path> | mcp --automation-read-root <dir> --automation-write-root <dir>");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod call_input_tests {
    use super::*;

    #[test]
    fn inline_json_is_unchanged() {
        assert_eq!(
            parse_call_input(r#"{"paths":["a.3mf"]}"#, io::empty()).unwrap(),
            json!({"paths":["a.3mf"]})
        );
    }

    #[test]
    fn stdin_accepts_large_unicode_batch_json() {
        let expected = json!({"paths": (0..2000)
            .map(|i| format!("D:/projects/\u{05de}\u{05d5}\u{05d3}\u{05dc}-{i:04}-example.3mf"))
            .collect::<Vec<_>>()});
        let bytes = serde_json::to_vec(&expected).unwrap();
        assert!(bytes.len() > 32_767);
        assert_eq!(parse_call_input("-", bytes.as_slice()).unwrap(), expected);
    }

    #[test]
    fn stdin_accepts_windows_utf8_bom_only_at_start() {
        let expected = json!({"source": "D:/projects/\u{05de}\u{05d5}\u{05d3}\u{05dc}.3mf"});
        let mut bytes = vec![0xef, 0xbb, 0xbf];
        bytes.extend(serde_json::to_vec(&expected).unwrap());
        assert_eq!(parse_call_input("-", bytes.as_slice()).unwrap(), expected);
        assert!(parse_call_input("-", [0xef, 0xbb, 0xbf].as_slice()).is_err());
        assert!(parse_call_input("-", b"{}\xef\xbb\xbf".as_slice()).is_err());
        assert!(parse_call_input("-", b"\xef\xbb\xbf\xef\xbb\xbf{}".as_slice()).is_err());
    }

    #[test]
    fn stdin_rejects_empty_malformed_and_trailing_json() {
        for bytes in [b"".as_slice(), b"{".as_slice(), b"{} {}".as_slice()] {
            assert!(parse_call_input("-", bytes).is_err());
        }
    }
}
