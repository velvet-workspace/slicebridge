"""Windows acceptance: direct installed QIDI selection vs existing bundle path."""
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import zipfile

root = Path(__file__).resolve().parent
exe, manifest = (Path(p).resolve() for p in sys.argv[1:3])
fixture = root.parent.parent / "tests/fixtures/bambu-mixed-three.3mf"
filaments = [f"Generic {m} @Qidi X-Plus 5 0.4 nozzle" for m in ("PLA", "PETG", "ABS")]
selection = {"manifest": str(manifest), "machine": "X-Plus 5 0.4 nozzle",
             "process": "0.20mm Standard @X-Plus 5", "filaments": filaments, "nozzle": "0.4"}

def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()

def cli(name, args):
    return json.loads(subprocess.check_output([str(exe), "call", name, json.dumps(args)], text=True, timeout=60))

def mcp(read, write, calls):
    req = [
        {"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"qidi-direct-smoke","version":"1"}}},
        {"jsonrpc":"2.0","method":"notifications/initialized"},
        {"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}},
    ]
    req += [{"jsonrpc":"2.0","id":i,"method":"tools/call","params":{"name":name,"arguments":args}} for i,(name,args) in enumerate(calls,3)]
    p = subprocess.run([str(exe),"mcp","--automation-read-root",str(read),"--automation-write-root",str(write)],
        input="\n".join(map(json.dumps,req))+"\n",capture_output=True,text=True,check=True,timeout=120)
    replies = {r["id"]:r["result"] for r in map(json.loads,p.stdout.splitlines())}
    return replies[2]["tools"], [(replies[i]["isError"],json.loads(replies[i]["content"][0]["text"])) for i in range(3,3+len(calls))]

def equal_archive(a, b):
    with zipfile.ZipFile(a) as za, zipfile.ZipFile(b) as zb:
        assert sorted(za.namelist()) == sorted(zb.namelist())
        assert all(za.read(n) == zb.read(n) for n in za.namelist())

def rejected(response, code):
    assert response[0] and response[1]["code"] == code, response

vendor_files = [manifest, *manifest.with_suffix("").rglob("*.json")]
before = {p:sha(p) for p in [fixture,*vendor_files]}
with tempfile.TemporaryDirectory(prefix="slicecraft-qidi-direct-") as tmp:
    scratch = Path(tmp)
    read, write, reference = [scratch/name for name in ("read","outputs","reference")]
    for directory in (read, write, reference):
        directory.mkdir()
    source = read/"source.3mf"
    source.write_bytes(fixture.read_bytes())
    copy_manifest = read/manifest.name
    shutil.copy2(manifest, copy_manifest)
    shutil.copytree(manifest.with_suffix(""),copy_manifest.with_suffix(""))
    copied = {p:sha(p) for p in read.rglob("*") if p.is_file()}
    for p in vendor_files:
        assert sha(read/p.relative_to(manifest.parent)) == before[p]
    confined_selection = {**selection,"manifest":str(copy_manifest)}
    old_bundle = cli("profiles_assemble_qidi",selection)
    profile = reference/"bundle.json"
    profile.write_text(json.dumps(old_bundle),encoding="utf-8")
    old_args = {"source":str(source),"bundle":str(profile)}
    ref_plan = cli("project_plan",old_args)
    ref = reference/"ref.3mf"
    ref_result = cli("project_convert",{**old_args,"destination":str(ref)})
    actual_plan = cli("project_plan_qidi",{"source":str(source),"selection":selection})
    assert actual_plan == {**ref_plan,"profile_source":"fresh_qidi_selection"}
    a,b = write/"cli.3mf",write/"mcp.3mf"
    conv = {"source":str(source),"selection":confined_selection}
    direct_plan = cli("project_plan_qidi",conv)
    direct = cli("project_convert_qidi",{**conv,"destination":str(a)})
    assert direct_plan == actual_plan
    assert direct["target"] == ref_result["target"]
    assert direct["receipt"] == ref_result["receipt"]
    assert direct["readback"] == ref_result["readback"]
    equal_archive(a,ref)
    assert sorted(p.name for p in write.iterdir()) == ["cli.3mf"]
    refused = scratch/"outside-write.3mf"
    nozzle_out = write/"nozzle.3mf"
    missing_out = write/"missing.3mf"
    tools, responses = mcp(read,write,[
        ("project_plan_qidi",conv),
        ("project_convert_qidi",{**conv,"destination":str(b)}),
        ("project_convert_qidi",{**conv,"destination":str(a)}),
        ("project_plan_qidi",{**conv,"source":str(fixture)}),
        ("project_plan_qidi",{**conv,"selection":selection}),
        ("project_plan_qidi",{**conv,"selection":{**confined_selection,"filaments":[filaments[0]]*2}}),
        ("project_convert_qidi",{**conv,"selection":{**confined_selection,"nozzle":"0.6"},"destination":str(nozzle_out)}),
        ("project_convert_qidi",{**conv,"destination":str(refused)}),
        ("project_convert_qidi",{**conv,"selection":{**confined_selection,"filaments":[filaments[0]]},"destination":str(missing_out)}),
        ("project_plan_qidi",{**conv,"bundle":str(profile)}),
    ])
    specs = {t["name"]:t for t in tools}
    assert specs["project_plan_qidi"]["annotations"]["readOnlyHint"] is True
    assert specs["project_convert_qidi"]["annotations"]["readOnlyHint"] is False
    assert responses[0] == (False,direct_plan)
    assert not responses[1][0]
    assert responses[1][1]["receipt"] == direct["receipt"]
    assert responses[1][1]["readback"] == direct["readback"]
    for response, code in zip(responses[2:],["destination_exists","outside_read_root","outside_read_root","invalid_input","bundle_assembly_failed","outside_write_root","conversion_failed","invalid_input"]):
        rejected(response,code)
    assert not refused.exists()
    assert sorted(p.name for p in write.iterdir()) == ["cli.3mf","mcp.3mf"]
    equal_archive(a,b)
    readback = cli("project_inspect",{"source":str(a)})
    original = cli("project_inspect",{"source":str(source)})
    assert readback == direct["readback"] == cli("project_inspect",{"source":str(b)}) == ref_result["readback"]
    assert readback["printer_model"] == "X-Plus 5" and readback["slice_caches"] == 0
    for k in ("vertices","triangles","objects","instances"):
        assert readback[k] == original[k]
    assert [s["type"] for s in direct["receipt"]["slots"]] == ["PLA","PETG","ABS"]
    assert {p:sha(p) for p in read.rglob("*") if p.is_file()} == copied
    assert sorted(p.name for p in reference.iterdir()) == ["bundle.json","ref.3mf"]
    assert json.loads(profile.read_text(encoding="utf-8")) == old_bundle
assert all(sha(p)==v for p,v in before.items())
print(json.dumps({"status":"PASS","direct_equals_bundle_route":True,"cli_mcp_equal":True,
    "no_intermediate_bundle":True,"plan_validation":direct_plan["validation"],"readback":readback,
    "source_materials":["PLA","PETG","ABS"],"vendor_files_unchanged":len(vendor_files),
    "refusals":8,"source_unchanged":True}))