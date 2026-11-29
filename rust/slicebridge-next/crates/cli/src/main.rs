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

fn serve(ctx: &Context) -> io::Result<()> {
    let input = io::stdin().lock();
    let mut output = io::stdout().lock();
    for line in input.lines() {
        let line = line?;
        let request: Value = match serde_json::from_str(&line) {
            Ok(value) => value,
            Err(_) => {
                writeln!(output, "{}", rpc_error(Value::Null, -32700, "Parse error"))?;
                output.flush()?;
                continue;
            }
        };
        let Some(id) = request.get("id").cloned() else {
            continue;
        };
        let reply = match request["method"].as_str() {
            Some("initialize") => respond(
                id,
                json!({
                    "protocolVersion":"2025-03-26", "capabilities":{"tools":{}},
                    "serverInfo":{"name":"slicebridge-next","version":env!("CARGO_PKG_VERSION")}
                }),
            ),
            Some("ping") => respond(id, json!({})),
            Some("tools/list") => respond(id, json!({"tools":tools()})),
            Some("tools/call") => {
                let name = request["params"]["name"].as_str().unwrap_or("");
                let arguments = request["params"]
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                let (data, is_error) = match call(ctx, name, arguments) {
                    Ok(data) => (data, false),
                    Err(error) => (json!(error), true),
                };
                respond(
                    id,
                    json!({"content":[{"type":"text","text":data.to_string()}],"isError":is_error}),
                )
            }
            _ => rpc_error(id, -32601, "Method not found"),
        };
        writeln!(output, "{reply}")?;
        output.flush()?;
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
