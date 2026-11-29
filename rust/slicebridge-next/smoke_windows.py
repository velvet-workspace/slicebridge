"""Run after cargo build -p slicebridge-next-cli on Windows."""
from pathlib import Path
import hashlib
import json
import subprocess

root = Path(__file__).resolve().parent
exe = root / "target" / "debug" / "slicebridge-next-cli.exe"
fixture = root.parent.parent / "tests" / "fixtures" / "bambu-one-color.3mf"
before = hashlib.sha256(fixture.read_bytes()).hexdigest()
args = {"source": str(fixture)}
cli = json.loads(subprocess.check_output(
    [str(exe), "call", "project_inspect", json.dumps(args)], text=True))
assert cli["triangles"] > 0 and cli["vertices"] > 0
listed = json.loads(subprocess.check_output([str(exe), "commands"], text=True))

def call(method, request_id, params):
    return {"jsonrpc": "2.0", "id": request_id, "method": method, "params": params}

requests = [
    call("initialize", 1, {"protocolVersion": "2025-03-26", "capabilities": {},
                          "clientInfo": {"name": "smoke", "version": "1"}}),
    {"jsonrpc": "2.0", "method": "notifications/initialized"},
    call("tools/list", 2, {}),
    call("tools/call", 3, {"name": "project_inspect", "arguments": args}),
    call("tools/call", 4, {"name": "project_inspect",
                          "arguments": {"source": str(root / "Cargo.toml")}}),
]
result = subprocess.run(
    [str(exe), "mcp", "--automation-read-root", str(fixture.parent),
     "--automation-write-root", str(root)],
    input="\n".join(map(json.dumps, requests)) + "\n",
    capture_output=True, text=True, check=True, timeout=20)
replies = {obj["id"]: obj for obj in map(json.loads, result.stdout.splitlines())}
assert replies[1]["result"]["serverInfo"]["name"] == "slicebridge-next"
assert replies[2]["result"]["tools"] == listed
assert not replies[3]["result"]["isError"]
assert json.loads(replies[3]["result"]["content"][0]["text"]) == cli
assert replies[4]["result"]["isError"]
assert json.loads(replies[4]["result"]["content"][0]["text"])["code"] == "outside_read_root"
assert hashlib.sha256(fixture.read_bytes()).hexdigest() == before
print(json.dumps({"status":"PASS", "fixture": fixture.name, "facts": cli,
                  "commands": len(listed), "mcp_cli_equal": True,
                  "outside_root_refused": True, "source_unchanged": True}))
