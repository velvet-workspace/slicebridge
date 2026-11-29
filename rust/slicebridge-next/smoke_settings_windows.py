"""Windows acceptance: shared settings registry, persisted readback and roots."""
from pathlib import Path
import json
import os
import subprocess
import tempfile

root = Path(__file__).resolve().parent
target = Path(os.environ.get("CARGO_TARGET_DIR", root / "target"))
exe = target / "debug/slicebridge-next-cli.exe"

def cli(name, args, expected_error=None):
    proc = subprocess.run([str(exe), "call", name, json.dumps(args)],
                          capture_output=True, text=True, timeout=20)
    if expected_error:
        assert proc.returncode != 0, proc
        value = json.loads(proc.stderr)
        assert value["code"] == expected_error, value
    else:
        assert proc.returncode == 0, proc
        value = json.loads(proc.stdout)
    return value

def mcp(read, write, calls):
    requests = [{"jsonrpc":"2.0","id":i,"method":"tools/call",
                 "params":{"name":name,"arguments":args}} for i,(name,args) in enumerate(calls,1)]
    proc = subprocess.run([str(exe), "mcp", "--automation-read-root", str(read),
                           "--automation-write-root", str(write)],
                          input="\n".join(map(json.dumps,requests))+"\n",
                          capture_output=True, text=True, check=True, timeout=20)
    replies = list(map(json.loads,proc.stdout.splitlines()))
    assert len(replies) == len(calls)
    assert [r["id"] for r in replies] == list(range(1,len(calls)+1))
    return [(r["result"]["isError"],json.loads(r["result"]["content"][0]["text"])) for r in replies]

with tempfile.TemporaryDirectory(prefix="slicecraft-settings-") as tmp:
    base = Path(tmp)
    read = base / "read"
    read.mkdir()
    write = read / "write"
    write.mkdir()
    outside = base / "outside"
    outside.mkdir()
    file = write / "prefs.json"
    args = {"path":str(file)}
    defaults = cli("settings-load", args)
    assert defaults["locale"] == "en" and defaults["direction"] == "ltr"
    assert defaults["exists"] is False and not file.exists()
    assert mcp(read,write,[("settings_load",args)]) == [(False,defaults)]
    save = {**args,"locale":"he","last_open_directory":r"C:\Models","last_save_directory":r"D:\Exports"}
    stored = cli("settings-save",save)
    assert stored["exists"] is True and stored["direction"] == "rtl"
    on_disk = json.loads(file.read_text(encoding="utf-8"))
    assert on_disk["schema_version"] == 1 and on_disk["locale"] == "he"
    assert on_disk["last_open_directory"] == save["last_open_directory"]
    assert mcp(read,write,[("settings_load",args)]) == [(False,stored)]
    replacement = {**args,"locale":"en"}
    saved = mcp(read,write,[("settings_save",replacement),("settings_load",args)])
    assert saved[0] == saved[1] and not saved[0][0]
    assert saved[0][1] == cli("settings_load",args)
    assert saved[0][1]["direction"] == "ltr" and saved[0][1]["last_open_directory"] is None
    assert list(write.iterdir()) == [file]
    outside_file = outside / "prefs.json"
    outside_args = {"path":str(outside_file)}
    readonly = read / "read_only.json"
    readonly.write_text('{"schema_version":1,"locale":"en"}',encoding="utf-8")
    before = readonly.read_bytes()
    errors = mcp(read,write,[
        ("settings_load",outside_args),
        ("settings_save",{**outside_args,"locale":"en"}),
        ("settings_save",{"path":str(readonly),"locale":"he"}),
    ])
    assert [x[1]["code"] for x in errors] == ["outside_read_root","outside_read_root","outside_write_root"]
    assert all(x[0] for x in errors) and not outside_file.exists()
    assert readonly.read_bytes() == before
    err = mcp(read,outside,[("settings_save",{**outside_args,"locale":"en"})])
    assert err[0][0] and err[0][1]["code"] == "outside_read_root"
    future = b'{"schema_version":2,"locale":"en","future":true}'
    file.write_bytes(future)
    cli("settings_save",replacement,"settings_version_unsupported")
    assert mcp(read,write,[("settings_load",args),("settings_save",replacement)]) == [
        (True,cli("settings_load",args,"settings_version_unsupported")),
        (True,cli("settings_save",replacement,"settings_version_unsupported")),
    ]
    assert file.read_bytes() == future
    file.write_bytes(b"not json")
    cli("settings_save",replacement,"settings_malformed")
    assert file.read_bytes() == b"not json"
    assert list(write.iterdir()) == [file]

listed = json.loads(subprocess.check_output([str(exe),"commands"],text=True))
tools = {t["name"]:t for t in listed}
assert tools["settings_load"]["annotations"]["readOnlyHint"] is True
assert tools["settings_save"]["annotations"]["readOnlyHint"] is False
assert tools["settings_save"]["annotations"]["destructiveHint"] is True
print(json.dumps({"status":"PASS","commands":len(tools),"cli_mcp_equal":True,
                  "settings_read_write":True,"root_boundaries":True,"unknown_version_preserved":True,
                  "malformed_preserved":True,"temporary_files_clean":True}))
