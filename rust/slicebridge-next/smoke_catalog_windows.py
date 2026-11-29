"""Windows acceptance: read an installed OEM manifest with CLI and MCP."""
from pathlib import Path
import hashlib
import json
import os
import subprocess

root = Path(__file__).resolve().parent
exe = root / "target/debug/slicebridge-next-cli.exe"
manifest = Path(os.environ.get("SLICECRAFT_OEM_MANIFEST", r"C:\Program Files\AnycubicSlicerNext\resources\profiles\Anycubic.json"))
before = hashlib.sha256(manifest.read_bytes()).hexdigest()
expected = json.loads(manifest.read_text(encoding="utf-8-sig"))
args = {"manifest": str(manifest)}
actual = json.loads(subprocess.check_output([str(exe), "call", "profiles_catalog", json.dumps(args)], text=True))
assert actual["vendor"] == expected["name"]
assert actual["counts"] == {k: len(expected[v]) for k, v in [
    ("models", "machine_model_list"), ("machines", "machine_list"),
    ("processes", "process_list"), ("materials", "filament_list")]}
assert actual["conversion_readiness"] == "not_validated"
requests = [
    {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "catalog-smoke", "version": "1"}}},
    {"jsonrpc": "2.0", "method": "notifications/initialized"},
    {"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "profiles_catalog", "arguments": args}},
]
r = subprocess.run([str(exe), "mcp", "--automation-read-root", str(manifest.parent), "--automation-write-root", str(root/"target")], input="\n".join(map(json.dumps, requests))+"\n", capture_output=True, text=True, check=True, timeout=20)
m = json.loads(r.stdout.splitlines()[-1])["result"]
assert not m["isError"] and json.loads(m["content"][0]["text"]) == actual
assert hashlib.sha256(manifest.read_bytes()).hexdigest() == before
print(json.dumps({"status": "PASS", "vendor": actual["vendor"], "counts": actual["counts"], "cli_mcp_equal": True, "source_unchanged": True}))
