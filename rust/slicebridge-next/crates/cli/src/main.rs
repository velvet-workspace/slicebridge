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

fn serve(ctx: &Context) -> io::Result<()> {
    let input = io::stdin().lock();
    let mut output = io::stdout().lock();
    for line in input.lines() {
        let line = line?;
        let reply = match serde_json::from_str(&line) {
            Ok(request) => handle_request(ctx, request),
            Err(_) => Some(rpc_error(Value::Null, -32700, "Parse error")),
        };
        if let Some(reply) = reply {
            writeln!(output, "{reply}")?;
            output.flush()?;
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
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
            let value: Value = match serde_json::from_str(input) {
                Ok(value) => value,
                Err(error) => {
                    eprintln!("{error}");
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
            eprintln!("Usage: slicebridge-next-cli commands | help <id> | call <id> <json> | mcp --automation-read-root <dir> --automation-write-root <dir>");
            ExitCode::FAILURE
        }
    }
}
