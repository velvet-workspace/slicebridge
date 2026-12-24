"""Windows acceptance for MCP JSON-RPC framing, validation and dispatch."""
from pathlib import Path
import json
import subprocess

root = Path(__file__).resolve().parent
exe = root / "target/debug/slicebridge-next-cli.exe"
fixture = root.parent.parent / "tests/fixtures/bambu-one-color.3mf"

def req(id_, method, params=None):
    message = {"jsonrpc": "2.0", "id": id_, "method": method}
    if params is not None:
        message["params"] = params
    return message

def init(version):
    return {"protocolVersion": version, "capabilities": {},
            "clientInfo": {"name": "protocol-smoke", "version": "1"}}

requests = [
    "{broken",
    json.dumps([]),
    json.dumps({"jsonrpc": "1.0", "id": "bad-version", "method": "ping"}),
    json.dumps({"jsonrpc": "2.0", "id": None, "method": "ping"}),
    json.dumps({"jsonrpc": "2.0", "id": True, "method": "ping"}),
    json.dumps({"jsonrpc": "2.0", "method": 7}),
    json.dumps(req("bad-init", "initialize", {})),
    json.dumps(req("init", "initialize", init("2099-01-01"))),
    json.dumps({"jsonrpc": "2.0", "method": "notifications/initialized"}),
    json.dumps({"jsonrpc": "2.0", "method": "tools/call",
                "params": {"name": "project_inspect", "arguments": {"source": str(fixture)}}}),
    json.dumps(req(0, "ping")),
    json.dumps(req("bad-list", "tools/list", [])),
    json.dumps(req("bad-name", "tools/call", {"name": 7})),
    json.dumps(req("bad-args", "tools/call", {"name": "project_inspect", "arguments": []})),
    json.dumps(req("unknown-method", "no/such/method")),
    json.dumps(req("unknown-tool", "tools/call", {"name": "no_such_tool"})),
    json.dumps(req("list", "tools/list")),
    json.dumps(req("inspect", "tools/call", {"name": "project_inspect",
                                             "arguments": {"source": str(fixture)}})),
]
result = subprocess.run(
    [str(exe), "mcp", "--automation-read-root", str(fixture.parent),
     "--automation-write-root", str(root)],
    input="\n".join(requests) + "\n", capture_output=True, text=True,
    check=True, timeout=20,
)
replies = [json.loads(line) for line in result.stdout.splitlines()]
assert len(replies) == 16, replies  # neither notification responds
assert all(r["jsonrpc"] == "2.0" for r in replies)
assert [r["error"]["code"] for r in replies[:6]] == [
    -32700, -32600, -32600, -32600, -32600, -32600
]
assert [r["id"] for r in replies[:6]] == [None, None, "bad-version", None, None, None]
by_id = {r["id"]: r for r in replies[6:]}
assert by_id["bad-init"]["error"]["code"] == -32602
assert by_id["init"]["result"]["protocolVersion"] == "2025-03-26"
assert by_id[0]["result"] == {}
for key in ("bad-list", "bad-name", "bad-args"):
    assert by_id[key]["error"]["code"] == -32602
assert by_id["unknown-method"]["error"]["code"] == -32601
assert by_id["unknown-tool"]["result"]["isError"] is True
assert json.loads(by_id["unknown-tool"]["result"]["content"][0]["text"])["code"] == "unknown_command"
listed = json.loads(subprocess.check_output([str(exe), "commands"], text=True))
assert by_id["list"]["result"]["tools"] == listed
actual = by_id["inspect"]["result"]
assert actual["isError"] is False
expected = json.loads(subprocess.check_output(
    [str(exe), "call", "project_inspect", json.dumps({"source": str(fixture)})], text=True))
assert json.loads(actual["content"][0]["text"]) == expected
print(json.dumps({"status": "PASS", "requests": len(requests), "responses": len(replies),
                  "notifications": 2, "registry_equal": True, "inspect_equal": True}))
