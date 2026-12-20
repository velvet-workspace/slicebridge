"""Windows acceptance: automatic installed OEM discovery, CLI/MCP parity and confinement."""
from pathlib import Path
import hashlib
import json
import os
import subprocess

root = Path(__file__).resolve().parent
exe = root / "target/debug/slicebridge-next-cli.exe"
program_files = Path(os.environ["ProgramFiles"])
manifest = program_files / "AnycubicSlicerNext/resources/profiles/Anycubic.json"
before = hashlib.sha256(manifest.read_bytes()).hexdigest()
expected = json.loads(manifest.read_text(encoding="utf-8-sig"))

def cli(args):
    return json.loads(subprocess.check_output(
        [str(exe), "call", "slicers_discover", json.dumps(args)], text=True, timeout=60))

def find_anycubic(result):
    return next(m for install in result["installations"] for m in install["manifests"]
                if Path(m["path"]).samefile(manifest))

actual = cli({"roots": [str(program_files)]})
automatic = cli({})
for result in (actual, automatic):
    found = find_anycubic(result)
    assert found["vendor"] == expected["name"]
    assert found["counts"]["machines"] == len(expected["machine_list"])
    assert result["conversion_readiness"] == "not_validated"
    assert result["executable_readiness"] == "not_validated"

requests = [
    {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "discovery-smoke", "version": "1"}}},
    {"jsonrpc": "2.0", "method": "notifications/initialized"},
    {"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "slicers_discover", "arguments": {}}},
    {"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "slicers_discover", "arguments": {"roots": [str(root)]}}},
]
r = subprocess.run([str(exe), "mcp", "--automation-read-root", str(program_files),
                    "--automation-write-root", str(root/"target")],
                   input="\n".join(map(json.dumps, requests))+"\n",
                   capture_output=True, text=True, check=True, timeout=60)
responses = {v["id"]: v["result"] for v in map(json.loads, r.stdout.splitlines())}
assert not responses[2]["isError"]
assert json.loads(responses[2]["content"][0]["text"]) == actual
assert responses[3]["isError"]
assert json.loads(responses[3]["content"][0]["text"])["code"] == "outside_read_root"
assert hashlib.sha256(manifest.read_bytes()).hexdigest() == before
print(json.dumps({"status": "PASS", "installations": len(actual["installations"]),
                  "manifest_count": sum(len(x["manifests"]) for x in actual["installations"]),
                  "rejected": len(actual["rejected_manifests"]),
                  "installation_names": [Path(x["installation_root"]).name for x in actual["installations"]],
                  "anycubic": find_anycubic(actual)["counts"], "automatic": True,
                  "cli_mcp_equal": True, "read_root_denial": True, "source_unchanged": True}))
