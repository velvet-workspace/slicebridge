"""Installed Anycubic defaults: exact declared names, receipts, CLI/MCP parity, read-only."""
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile

exe, manifest = (Path(p).resolve() for p in sys.argv[1:3])
machine = "Anycubic Kobra 3 0.4 nozzle"
args = {"manifest": str(manifest), "machine": machine}
def cli(name, arguments):
    return json.loads(subprocess.check_output(
        [str(exe), "call", name, json.dumps(arguments)], text=True, timeout=60))
def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()

before = {p: sha(p) for p in [manifest, *manifest.with_suffix("").rglob("*.json")]}
machine_receipt = cli("profiles_resolve", {"manifest": str(manifest), "category": "machine", "name": machine})
defaults = cli("profiles_defaults", args)
profile = machine_receipt["profile"]
assert defaults["machine"] == machine
assert defaults["compatibility"] == "not_evaluated"
assert defaults["conversion_readiness"] == "not_validated"
assert defaults["process"]["name"] == profile["default_print_profile"]
assert defaults["process"]["status"] == "resolved"
assert defaults["process"]["resolution"] == cli("profiles_resolve", {
    "manifest": str(manifest), "category": "process", "name": profile["default_print_profile"]})
slots = defaults["filaments"]["slots"]
assert defaults["filaments"]["status"] == "declared"
assert [slot["name"] for slot in slots] == profile["default_filament_profile"]
for index, slot in enumerate(slots):
    assert slot["index"] == index and slot["status"] == "resolved"
    assert slot["resolution"] == cli("profiles_resolve", {
        "manifest": str(manifest), "category": "filament", "name": slot["name"]})
def mcp(read_root, write_root, calls):
    requests = [
        {"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"defaults-smoke","version":"1"}}},
        {"jsonrpc":"2.0","method":"notifications/initialized"},
        {"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}},
    ]
    requests += [{"jsonrpc":"2.0","id":i,"method":"tools/call","params":{"name":"profiles_defaults","arguments":a}} for i,a in enumerate(calls,3)]
    result = subprocess.run([str(exe),"mcp","--automation-read-root",str(read_root),"--automation-write-root",str(write_root)],
        input="\n".join(map(json.dumps,requests))+"\n",text=True,capture_output=True,check=True,timeout=60)
    return {v["id"]:v["result"] for v in map(json.loads,result.stdout.splitlines())}
with tempfile.TemporaryDirectory(prefix="slicecraft-defaults-smoke-") as tmp:
    scratch = Path(tmp)
    r = mcp(manifest.parent, scratch, [args, {**args, "unexpected": True}, {**args, "machine": "not a listed machine"}])
    spec = next(t for t in r[2]["tools"] if t["name"] == "profiles_defaults")
    assert spec["annotations"]["readOnlyHint"]
    assert not r[3]["isError"] and json.loads(r[3]["content"][0]["text"]) == defaults
    for i, code in [(4,"invalid_input"),(5,"unknown_profile")]:
        assert r[i]["isError"] and json.loads(r[i]["content"][0]["text"])["code"] == code
    r = mcp(scratch, scratch, [args])
    assert r[3]["isError"] and json.loads(r[3]["content"][0]["text"])["code"] == "outside_read_root"
    assert not list(scratch.iterdir())
assert all(sha(p) == v for p, v in before.items())
print(json.dumps({"status":"PASS","machine":machine,"process":defaults["process"]["name"],"filaments":[s["name"] for s in slots],"cli_mcp_equal":True,"outside_read_refused":True,"vendor_files_unchanged":len(before)}))