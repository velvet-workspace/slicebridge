"""Windows acceptance: resolve real installed OEM profile inheritance through CLI and MCP."""
import hashlib
import json
import os
from pathlib import Path
import subprocess

root = Path(__file__).resolve().parent
exe = root / "target/debug/slicebridge-next-cli.exe"
manifest = Path(os.environ.get("SLICECRAFT_OEM_MANIFEST", r"C:\Program Files\AnycubicSlicerNext\resources\profiles\Anycubic.json"))
manifest_data = json.loads(manifest.read_text(encoding="utf-8-sig"))
cases = [
    ("machine", "machine_list", "Anycubic Kobra 3 0.4 nozzle"),
    ("process", "process_list", "0.20mm Standard @Anycubic Kobra 3 0.4 nozzle"),
    ("filament", "filament_list", "Anycubic PLA @Anycubic Kobra 3 0.4 nozzle"),
]
hashes = {manifest: hashlib.sha256(manifest.read_bytes()).hexdigest()}
actuals = []
args_list = []
for category, list_key, name in cases:
    entry = next(e for e in manifest_data[list_key] if e["name"] == name)
    path = manifest.with_suffix("") / entry["sub_path"]
    chain = []
    while True:
        data = json.loads(path.read_text(encoding="utf-8-sig"))
        hashes[path] = hashlib.sha256(path.read_bytes()).hexdigest()
        chain.append((path, data))
        parent = data.get("inherits")
        if not parent:
            break
        path = path.parent / (parent + ".json")
    expected = {}
    origins = {}
    for i in reversed(range(len(chain))):
        for key, value in chain[i][1].items():
            if key != "inherits":
                expected[key] = value
                origins[key] = i
    args = {"manifest": str(manifest), "category": category, "name": name}
    args_list.append(args)
    actual = json.loads(subprocess.check_output([str(exe), "call", "profiles_resolve", json.dumps(args)], text=True, timeout=30))
    actuals.append(actual)
    assert actual["profile"] == expected and actual["key_origin"] == origins
    assert actual["name"] == name and actual["profile"]["name"] == name
    assert len(actual["chain"]) == len(chain)
    for got, (file, data) in zip(actual["chain"], chain):
        assert Path(got["path"]).samefile(file)
        assert got["inherits"] == (data.get("inherits") or None)
    assert actual["conversion_readiness"] == "not_validated"
    assert actual["compatibility"] == "not_evaluated"
requests = [
    {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "resolve-smoke", "version": "1"}}},
    {"jsonrpc": "2.0", "method": "notifications/initialized"},
] + [{"jsonrpc": "2.0", "id": i+2, "method": "tools/call", "params": {"name": "profiles_resolve", "arguments": args}} for i,args in enumerate(args_list)]
r = subprocess.run([str(exe), "mcp", "--automation-read-root", str(manifest.parent), "--automation-write-root", str(root/"target")],
                   input="\n".join(map(json.dumps, requests))+"\n", capture_output=True, text=True, check=True, timeout=30)
responses = {v["id"]: v["result"] for v in map(json.loads, r.stdout.splitlines())}
for i, actual in enumerate(actuals):
    assert not responses[i+2]["isError"]
    assert json.loads(responses[i+2]["content"][0]["text"]) == actual
for path, digest in hashes.items():
    assert hashlib.sha256(path.read_bytes()).hexdigest() == digest
print(json.dumps({"status": "PASS", "profiles": [{"category": case[0], "name": case[2], "chain": len(a["chain"]), "resolved_keys": len(a["profile"])} for case,a in zip(cases,actuals)], "cli_mcp_equal": True, "source_files_unchanged": len(hashes), "compatibility": "not_evaluated"}))
