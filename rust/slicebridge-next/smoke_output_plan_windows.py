"""Actual Windows acceptance: scoped output planning through CLI/MCP and real batch conversion."""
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
bundle = Path(os.environ["SLICECRAFT_TEST_OEM_BUNDLE"])
digest = lambda p: hashlib.sha256(p.read_bytes()).hexdigest()

def cli(name, args):
    proc = subprocess.run([str(exe),"call",name,json.dumps(args)],capture_output=True,text=True,timeout=30,check=True)
    return json.loads(proc.stdout)

def mcp(read,write,calls):
    requests = [{"jsonrpc":"2.0","id":i,"method":"tools/call",
                 "params":{"name":name,"arguments":args}} for i,(name,args) in enumerate(calls,1)]
    proc = subprocess.run([str(exe),"mcp","--automation-read-root",str(read),
                           "--automation-write-root",str(write)],
                          input="\n".join(map(json.dumps,requests))+"\n",
                          capture_output=True,text=True,check=True,timeout=60)
    replies = list(map(json.loads,proc.stdout.splitlines()))
    assert [r["id"] for r in replies] == list(range(1,len(calls)+1))
    return [(r["result"]["isError"],json.loads(r["result"]["content"][0]["text"])) for r in replies]

with tempfile.TemporaryDirectory(prefix="slicecraft-output-plan-") as tmp:
    base = Path(tmp)
    read = base / "sources"
    write = base / "outputs"
    outside = base / "sources-other"
    for p in [read,write,outside,read/"a",read/"b"]:
        p.mkdir()
    a,b,secret = read/"a"/"project.3mf",read/"b"/"project.3mf",outside/"project.3mf"
    for p in [a,b,secret]:
        shutil.copyfile(fixture,p)
    profile = read/"profile.json"
    shutil.copyfile(bundle,profile)
    preserved = write/"project-qidi.3mf"
    preserved.write_bytes(b"already exists")
    before = {p:digest(p) for p in [fixture,bundle,a,b,secret,profile,preserved]}
    args = {"sources":[str(a),str(b)],"output_dir":str(write),"target_slug":"qidi"}
    plan = cli("project_output_plan",args)
    assert mcp(read,write,[("project_output_plan",args)]) == [(False,plan)]
    assert plan["planned"]==2 and plan["rejected"]==0
    assert [i["file_name"] for i in plan["items"]]==["project-qidi-2.3mf","project-qidi-3.3mf"]
    assert list(write.iterdir())==[preserved]
    assert cli("project_output_plan",args)==plan
    denied = {**args,"sources":[str(secret),str(a),str(read/"missing.3mf"),str(read/".."/"sources-other"/"project.3mf")]}
    denied_plan = mcp(read,write,[("project_output_plan",denied)])[0]
    assert not denied_plan[0] and denied_plan[1]["planned"]==1
    assert [i.get("error",{}).get("code","planned") for i in denied_plan[1]["items"]]==[
        "outside_read_root","planned","source_missing","outside_read_root"]
    denied_output = mcp(read,write,[("project_output_plan",{**args,"output_dir":str(outside)})])[0]
    assert denied_output[0] and denied_output[1]["code"]=="outside_write_root"
    alias = read/"alias.3mf"
    alias.symlink_to(secret)
    try:
        aliased = mcp(read,write,[("project_output_plan",{**args,"sources":[str(alias)]})])[0]
        assert not aliased[0] and aliased[1]["items"][0]["error"]["code"]=="outside_read_root"
    finally:
        alias.unlink()
    items = [{"source":i["source"],"bundle":str(profile),"destination":i["destination"]} for i in plan["items"]]
    result = mcp(read,write,[("project_convert_batch",{"items":items})])[0]
    assert not result[0] and result[1]["succeeded"]==2 and result[1]["failed"]==0
    assert "cancelled" not in result[1]
    original = cli("project_inspect",{"source":str(a)})
    for item in items:
        output = cli("project_inspect",{"source":item["destination"]})
        for key in ["vertices","triangles","objects","instances"]:
            assert output[key]==original[key]
        assert output["slice_caches"]==0
    stale = mcp(read,write,[("project_convert_batch",{"items":items})])[0]
    assert not stale[0] and stale[1]["failed"]==2
    assert all(i["error"]["code"]=="destination_exists" for i in stale[1]["items"])
    assert all(digest(p)==h for p,h in before.items())
    assert len(list(write.iterdir()))==3

listed=json.loads(subprocess.check_output([str(exe),"commands"],text=True))
spec=next(t for t in listed if t["name"]=="project_output_plan")
assert spec["annotations"]["readOnlyHint"] is True
print(json.dumps({"status":"PASS","commands":len(listed),"cli_mcp_equal":True,
                  "disjoint_roots":True,"outside_source_output_and_symlink_refused":True,
                  "preview_no_writes":True,"actual_converted":2,"reopened_geometry_cache_free":True,
                  "stale_plan_no_overwrite":True,"sources_bundle_existing_output_unchanged":True}))
