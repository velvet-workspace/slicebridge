"""Actual Windows acceptance: typed project intake through CLI and MCP."""
from pathlib import Path
import hashlib
import json
import os
import shutil
import subprocess
import tempfile

root = Path(__file__).resolve().parent
exe = Path(os.environ.get("CARGO_TARGET_DIR", root / "target")) / "debug/slicebridge-next-cli.exe"
fixture = root.parent.parent / "tests/fixtures/bambu-one-color.3mf"
original = hashlib.sha256(fixture.read_bytes()).hexdigest()

def cli(selections):
    data = {"selections":list(map(str,selections))}
    return json.loads(subprocess.check_output([str(exe),"call","project_intake",json.dumps(data)],text=True,timeout=20))

def mcp(read, write, selections):
    args = {"selections":list(map(str,selections))}
    request = {"jsonrpc":"2.0","id":1,"method":"tools/call",
               "params":{"name":"project_intake","arguments":args}}
    proc = subprocess.run([str(exe),"mcp","--automation-read-root",str(read),
                           "--automation-write-root",str(write)],
                          input=json.dumps(request)+"\n",capture_output=True,text=True,check=True,timeout=20)
    reply = json.loads(proc.stdout)["result"]
    assert reply["isError"] is False, reply
    return json.loads(reply["content"][0]["text"])

with tempfile.TemporaryDirectory(prefix="slicecraft-intake-") as tmp:
    base = Path(tmp)
    allowed = base / "allowed"
    allowed.mkdir()
    folder = allowed / "models"
    folder.mkdir()
    a, b = folder / "a.3mf", folder / "b.3MF"
    for path in [a,b]:
        shutil.copyfile(fixture,path)
    (folder / "ignore.txt").write_text("not a model",encoding="utf-8")
    nested = folder / "nested"
    nested.mkdir()
    shutil.copyfile(fixture,nested / "do-not-recurse.3mf")
    outside = base / "allowed-other"
    outside.mkdir()
    secret = outside / "must-not-enumerate.3mf"
    shutil.copyfile(fixture,secret)
    missing = allowed / "missing.3mf"
    selections = [b,folder,missing]
    result = cli(selections)
    assert result == mcp(allowed,allowed,selections)
    assert result["accepted_count"] == 2
    assert [i["status"] for i in result["items"]] == [
        "accepted","accepted","duplicate","unsupported","unsupported","missing"]
    accepted = [i for i in result["items"] if i["status"] == "accepted"]
    assert [Path(i["canonical_path"]).name for i in accepted] == ["b.3MF","a.3mf"]
    scoped = mcp(allowed,allowed,[outside,secret,allowed / ".." / "allowed-other",a])
    assert scoped["accepted_count"] == 1
    assert [i["status"] for i in scoped["items"]] == [
        "outside_read_root","outside_read_root","invalid_path","accepted"]
    assert all(i["canonical_path"] is None for i in scoped["items"][:3])
    assert len(scoped["items"]) == 4  # No child listing from denied folder.
    assert all(hashlib.sha256(p.read_bytes()).hexdigest()==original for p in [a,b,secret,fixture])

listed = json.loads(subprocess.check_output([str(exe),"commands"],text=True))
spec = next(t for t in listed if t["name"]=="project_intake")
assert spec["annotations"]["readOnlyHint"] is True
print(json.dumps({"status":"PASS","commands":len(listed),"cli_mcp_equal":True,
                  "accepted":2,"dedup":True,"nonrecursive":True,
                  "outside_directory_not_enumerated":True,"source_unchanged":True}))
