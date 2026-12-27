"""Registered batch CLI/MCP acceptance using a previously resolved real OEM bundle."""
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import zipfile

root = Path(__file__).resolve().parent
exe = root / "target/debug/slicebridge-next-cli.exe"
fixture = root.parent.parent / "tests/fixtures/bambu-one-color.3mf"
bundle = Path(sys.argv[1]).resolve()
def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()
def cli(name, args):
    return json.loads(subprocess.check_output([str(exe), "call", name, json.dumps(args)], text=True))
original = digest(fixture), digest(bundle)
with tempfile.TemporaryDirectory(prefix="batch-smoke-", dir=root / "target") as tmp:
    scratch = Path(tmp)
    source = scratch / "source.3mf"
    profile = scratch / "profile.json"
    source.write_bytes(fixture.read_bytes())
    profile.write_bytes(bundle.read_bytes())
    def arguments(prefix):
        return {"items": [{"source": str(source if i != 1 else scratch / "missing.3mf"), "bundle": str(profile), "destination": str(scratch / f"{prefix}-{i}.3mf")} for i in range(3)]}
    first = cli("project_convert_batch", arguments("cli"))
    req = [
        {"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"batch-smoke","version":"1"}}},
        {"jsonrpc":"2.0","method":"notifications/initialized"},
        {"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}},
        {"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"project_convert_batch","arguments":arguments("mcp")}}
    ]
    p = subprocess.run([str(exe),"mcp","--automation-read-root",str(scratch),"--automation-write-root",str(scratch)],input="\n".join(map(json.dumps,req))+"\n",text=True,capture_output=True,check=True,timeout=60)
    replies = {r["id"]:r["result"] for r in map(json.loads,p.stdout.splitlines())}
    tool = next(t for t in replies[2]["tools"] if t["name"]=="project_convert_batch")
    assert tool["annotations"]["readOnlyHint"] is False
    assert not replies[3]["isError"]
    second = json.loads(replies[3]["content"][0]["text"])
    for result in (first,second):
        assert (result["total"],result["succeeded"],result["failed"]) == (3,2,1)
        assert [i["status"] for i in result["items"]] == ["succeeded","failed","succeeded"]
    assert first["items"][1]["error"] == second["items"][1]["error"]
    original_geometry = cli("project_inspect",{"source":str(source)})
    for i in (0,2):
        a,b = scratch/f"cli-{i}.3mf", scratch/f"mcp-{i}.3mf"
        assert first["items"][i]["result"]["receipt"] == second["items"][i]["result"]["receipt"]
        with zipfile.ZipFile(a) as za, zipfile.ZipFile(b) as zb:
            assert sorted(za.namelist()) == sorted(zb.namelist())
            assert all(za.read(n)==zb.read(n) for n in za.namelist())
        for f in (a,b):
            geometry=cli("project_inspect",{"source":str(f)})
            assert (geometry["vertices"],geometry["triangles"]) == (original_geometry["vertices"],original_geometry["triangles"])
    assert not (scratch/"cli-1.3mf").exists() and not (scratch/"mcp-1.3mf").exists()
    assert (digest(source),digest(profile)) == original
assert (digest(fixture),digest(bundle)) == original
print(json.dumps({"status":"PASS","cli_success":2,"mcp_success":2,"intentional_failure_each":1,"receipts_equal":True,"zip_payload_equal":True,"geometry_preserved":True,"source_bundle_unchanged":True}))
