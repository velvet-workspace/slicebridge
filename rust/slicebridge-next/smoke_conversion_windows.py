"""Windows acceptance: resolve a real installed OEM profile with the frozen read-only resolver as a test-only fixture; exercise only the new command engine for conversion."""
from pathlib import Path
import json, subprocess, hashlib, tempfile, zipfile
root=Path(__file__).resolve().parent
scratch=root/"target"/"profile-export"
(scratch/"src").mkdir(parents=True,exist_ok=True)
(scratch/"Cargo.toml").write_text('[workspace]\n[package]\nname="next-profile-fixture"\nversion="0.1.0"\nedition="2021"\n[dependencies]\nserde_json="=1.0.154"\n',encoding="utf-8")
(scratch/"src"/"main.rs").write_text('''#[path = "../../../../slicebridge-alpha/src/oem.rs"]
mod oem;
fn main() {
    for target in ["qidi", "u1", "c5", "cc2"] {
        match oem::resolve(target, "0.4", &std::collections::BTreeMap::new()) {
            Ok(bundle) => { println!("{}", bundle); return; }
            Err(e) => eprintln!("{target}: {e}")
        }
    }
    std::process::exit(2);
}
''',encoding="utf-8")
r=subprocess.run(["cargo","run","--quiet","--offline","--manifest-path",str(scratch/"Cargo.toml")],check=True,capture_output=True,text=True)
bundle=json.loads(r.stdout)
print(json.dumps({"resolved_target":bundle["target"],"model":bundle["profile"]["display_name"]}),flush=True)
exe=root/"target"/"debug"/"slicebridge-next-cli.exe"
fixture=root.parent.parent/"tests"/"fixtures"/"bambu-one-color.3mf"
before=hashlib.sha256(fixture.read_bytes()).hexdigest()
testdir=Path(tempfile.mkdtemp(prefix="conversion-smoke-",dir=root/"target"))
source=testdir/"source.3mf"
source.write_bytes(fixture.read_bytes())
profile=testdir/"profile.json"
profile.write_text(json.dumps(bundle),encoding="utf-8")
def cli(name,args):
    return json.loads(subprocess.check_output([str(exe),"call",name,json.dumps(args)],text=True))
args={"source":str(source),"bundle":str(profile)}
plan=cli("project_plan",args)
a=testdir/"cli.3mf"; b=testdir/"mcp.3mf"
result=cli("project_convert",{**args,"destination":str(a)})
def call(i,name,args):
    return {"jsonrpc":"2.0","id":i,"method":"tools/call","params":{"name":name,"arguments":args}}
req=[{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"conversion-smoke","version":"1"}}},{"jsonrpc":"2.0","method":"notifications/initialized"},call(2,"project_plan",args),call(3,"project_convert",{**args,"destination":str(b)}),call(4,"project_convert",{**args,"destination":str(a)}),call(5,"project_convert",{**args,"destination":str(testdir.parent/"outside.3mf")})]
proc=subprocess.run([str(exe),"mcp","--automation-read-root",str(testdir),"--automation-write-root",str(testdir)],input="\n".join(map(json.dumps,req))+"\n",capture_output=True,text=True,check=True,timeout=60)
replies={r["id"]:r["result"] for r in map(json.loads,proc.stdout.splitlines())}
def data(i): return json.loads(replies[i]["content"][0]["text"])
assert not replies[2]["isError"] and data(2)==plan
assert not replies[3]["isError"] and data(3)["receipt"]==result["receipt"]
assert replies[4]["isError"] and data(4)["code"]=="destination_exists"
assert replies[5]["isError"] and data(5)["code"]=="outside_write_root"
assert a.is_file() and b.is_file()
with zipfile.ZipFile(a) as za, zipfile.ZipFile(b) as zb:
    assert sorted(za.namelist()) == sorted(zb.namelist())
    assert all(za.read(name) == zb.read(name) for name in za.namelist())
assert cli("project_inspect",{"source":str(a)})==cli("project_inspect",{"source":str(b)})
assert cli("project_inspect",{"source":str(a)})["triangles"]==cli("project_inspect",{"source":str(source)})["triangles"]
assert hashlib.sha256(fixture.read_bytes()).hexdigest()==before==hashlib.sha256(source.read_bytes()).hexdigest()
evidence={"status":"PASS","target":bundle["target"],"printer":bundle["profile"]["display_name"],"fixture":fixture.name,"plan":plan,"geometry":cli("project_inspect",{"source":str(a)}),"receipt_match":True,"zip_payload_match":True,"source_unchanged":True,"overwrite_refused":True,"outside_write_refused":True,"output_dir":str(testdir)}
(testdir/"receipt.json").write_text(json.dumps(evidence,indent=2),encoding="utf-8")
print(json.dumps(evidence),flush=True)
