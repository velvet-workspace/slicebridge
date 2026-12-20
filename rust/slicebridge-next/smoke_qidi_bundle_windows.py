"""Windows acceptance: assemble fresh installed QIDI profiles, then convert a mixed-material fixture."""
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import zipfile

root = Path(__file__).resolve().parent
exe, manifest = (Path(p).resolve() for p in sys.argv[1:3])
fixture = root.parent.parent / "tests/fixtures/bambu-mixed-three.3mf"


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def cli(name, args):
    return json.loads(subprocess.check_output([str(exe), "call", name, json.dumps(args)], text=True, timeout=60))


def mcp(read, write, calls):
    req = [
        {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "qidi-bundle-smoke", "version": "1"}}},
        {"jsonrpc": "2.0", "method": "notifications/initialized"},
        {"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}},
    ]
    req += [{"jsonrpc":"2.0","id":i,"method":"tools/call","params":{"name":name,"arguments":args}} for i,(name,args) in enumerate(calls,3)]
    p = subprocess.run([str(exe),"mcp","--automation-read-root",str(read),"--automation-write-root",str(write)],input="\n".join(map(json.dumps,req))+"\n",capture_output=True,text=True,check=True,timeout=60)
    replies = {r["id"]:r["result"] for r in map(json.loads,p.stdout.splitlines())}
    return replies[2]["tools"], [(replies[i]["isError"],json.loads(replies[i]["content"][0]["text"])) for i in range(3,3+len(calls))]


args = {"manifest":str(manifest),"machine":"X-Plus 5 0.4 nozzle","process":"0.20mm Standard @X-Plus 5","filaments":[f"Generic {m} @Qidi X-Plus 5 0.4 nozzle" for m in ("PLA","PETG","ABS")],"nozzle":"0.4"}
vendor_files = [manifest] + list(manifest.with_suffix("").rglob("*.json"))
before = {p:sha(p) for p in [fixture,*vendor_files]}
with tempfile.TemporaryDirectory(prefix="slicecraft-qidi-") as tmp:
    scratch=Path(tmp)
    bundle=cli("profiles_assemble_qidi",args)
    tools, responses=mcp(manifest.parent,scratch,[
        ("profiles_assemble_qidi",args),
        ("profiles_assemble_qidi",{**args,"filaments":[args["filaments"][0]]*2}),
        ("profiles_assemble_qidi",{**args,"nozzle":"0.6"}),
    ])
    assert next(t for t in tools if t["name"]=="profiles_assemble_qidi")["annotations"]["readOnlyHint"] is True
    assert responses[0]==(False,bundle)
    assert responses[1][0] and responses[1][1]["code"]=="invalid_input"
    assert responses[2][0] and responses[2][1]["code"]=="bundle_assembly_failed"
    profile=scratch/"bundle.json"
    profile.write_text(json.dumps(bundle),encoding="utf-8")
    source=scratch/"source.3mf"
    source.write_bytes(fixture.read_bytes())
    a,b=scratch/"cli.3mf",scratch/"mcp.3mf"
    conv={"source":str(source),"bundle":str(profile)}
    plan=cli("project_plan",conv)
    result=cli("project_convert",{**conv,"destination":str(a)})
    _, responses=mcp(scratch,scratch,[
        ("profiles_assemble_qidi",args),
        ("project_plan",conv),
        ("project_convert",{**conv,"destination":str(b)}),
        ("project_convert",{**conv,"destination":str(a)}),
    ])
    assert responses[0][0] and responses[0][1]["code"]=="outside_read_root"
    assert responses[1]==(False,plan)
    assert not responses[2][0]
    assert responses[2][1]["receipt"]==result["receipt"]
    assert responses[2][1]["readback"]==result["readback"]
    assert responses[3][0] and responses[3][1]["code"]=="destination_exists"
    with zipfile.ZipFile(a) as za,zipfile.ZipFile(b) as zb:
        assert sorted(za.namelist())==sorted(zb.namelist())
        assert all(za.read(n)==zb.read(n) for n in za.namelist())
    readback=cli("project_inspect",{"source":str(a)})
    original=cli("project_inspect",{"source":str(source)})
    assert readback==result["readback"]==cli("project_inspect",{"source":str(b)})
    assert readback["printer_model"]=="X-Plus 5" and readback["slice_caches"]==0
    for k in ("vertices","triangles","objects","instances"):
        assert readback[k]==original[k]
    assert [s["type"] for s in result["receipt"]["slots"]]==["PLA","PETG","ABS"]
    assert sha(source)==before[fixture]
    assert json.loads(profile.read_text(encoding="utf-8"))==bundle
assert all(sha(p)==v for p,v in before.items())
print(json.dumps({"status":"PASS","assembly_cli_mcp_equal":True,"conversion_cli_mcp_equal":True,"plan":plan["validation"],"readback":readback,"source_materials":["PLA","PETG","ABS"],"vendor_files_unchanged":len(vendor_files),"outside_read_refused":True,"duplicate_and_nozzle_rejected":True,"overwrite_refused":True,"source_unchanged":True}))
