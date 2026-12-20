"""Windows acceptance for integrated source detail and conversion readback commands."""
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import zipfile

root = Path(__file__).resolve().parent
exe, bundle = map(lambda p: Path(p).resolve(), sys.argv[1:3])
fixture = root.parent.parent / "tests/fixtures/bambu-one-color.3mf"
mixed = root.parent.parent / "tests/fixtures/bambu-mixed-nozzle-0.2.3mf"


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def cli(name, args):
    return json.loads(subprocess.check_output([str(exe), "call", name, json.dumps(args)], text=True, timeout=60))


def call(i, name, args):
    return {"jsonrpc": "2.0", "id": i, "method": "tools/call", "params": {"name": name, "arguments": args}}


before = {p: sha(p) for p in (fixture, mixed, bundle)}
with tempfile.TemporaryDirectory(prefix="slicecraft-integrated-") as d:
    scratch = Path(d)
    source, multi, profile = scratch / "source.3mf", scratch / "mixed.3mf", scratch / "profile.json"
    for old, new in ((fixture, source), (mixed, multi), (bundle, profile)):
        new.write_bytes(old.read_bytes())
    detail_args = {"source": str(source)}
    multi_args = {"source": str(multi)}
    a, b = scratch / "cli.3mf", scratch / "mcp.3mf"
    conv_args = {"source": str(source), "bundle": str(profile)}
    details = cli("project_source_details", detail_args)
    multi_details = cli("project_source_details", multi_args)
    converted = cli("project_convert", {**conv_args, "destination": str(a)})
    requests = [
        {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "source-details-smoke", "version": "1"}}},
        {"jsonrpc": "2.0", "method": "notifications/initialized"},
        {"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}},
        call(3, "project_source_details", detail_args),
        call(4, "project_source_details", multi_args),
        call(5, "project_source_details", {"source": str(fixture)}),
        call(6, "project_convert", {**conv_args, "destination": str(b)}),
        call(7, "project_convert", {**conv_args, "destination": str(a)}),
        call(8, "project_source_details", {"source": str(profile)}),
    ]
    run = subprocess.run(
        [str(exe), "mcp", "--automation-read-root", str(scratch), "--automation-write-root", str(scratch)],
        input="\n".join(map(json.dumps, requests)) + "\n",
        capture_output=True, text=True, check=True, timeout=60,
    )
    replies = {r["id"]: r["result"] for r in map(json.loads, run.stdout.splitlines())}
    def data(i):
        return json.loads(replies[i]["content"][0]["text"])
    tool = next(t for t in replies[2]["tools"] if t["name"] == "project_source_details")
    assert tool["annotations"]["readOnlyHint"] is True
    assert not replies[3]["isError"] and data(3) == details
    assert not replies[4]["isError"] and data(4) == multi_details
    assert details["metadata"]["plates"] == 1
    assert details["nozzle"]["source_nozzle_assumed"] is True
    assert [f["type"] for f in multi_details["metadata"]["filaments"]] == ["PLA", "PETG", "ABS"]
    assert multi_details["nozzle"]["source_nozzle"] == "0.2"
    assert multi_details["nozzle"]["source_nozzle_assumed"] is False
    assert replies[5]["isError"] and data(5)["code"] == "outside_read_root"
    assert replies[8]["isError"] and data(8)["code"] == "invalid_input"
    assert not replies[6]["isError"] and data(6)["readback"] == converted["readback"]
    assert data(6)["receipt"] == converted["receipt"]
    assert replies[7]["isError"] and data(7)["code"] == "destination_exists"
    with zipfile.ZipFile(a) as za, zipfile.ZipFile(b) as zb:
        assert sorted(za.namelist()) == sorted(zb.namelist())
        assert all(za.read(n) == zb.read(n) for n in za.namelist())
    for output in (a, b):
        actual = cli("project_inspect", {"source": str(output)})
        assert actual == converted["readback"] and actual["slice_caches"] == 0
        assert (actual["vertices"], actual["triangles"]) == (details["geometry"]["vertices"], details["geometry"]["triangles"])
    assert (sha(source), sha(multi), sha(profile)) == (before[fixture], before[mixed], before[bundle])
assert all(sha(path) == digest for path, digest in before.items())
print(json.dumps({"status": "PASS", "cli_mcp_details_equal": True, "explicit_and_assumed_nozzle": True, "outside_read_refused": True, "wrong_extension_refused": True, "conversion_readback_equal": True, "cache_free": True, "overwrite_refused": True, "source_and_bundle_unchanged": True}))
