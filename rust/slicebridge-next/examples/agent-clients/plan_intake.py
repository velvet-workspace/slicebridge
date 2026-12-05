"""Read-only SliceCraft MCP intake and output-name preview; not conversion readiness."""
import argparse
import json
import subprocess
import sys
from pathlib import Path

def invoke(exe, read, write, name, args):
    request = [
        {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-03-26", "capabilities": {},
            "clientInfo": {"name": "slicecraft-intake-preview", "version": "1"}}},
        {"jsonrpc": "2.0", "method": "notifications/initialized"},
        {"jsonrpc": "2.0", "id": 2, "method": "tools/call",
         "params": {"name": name, "arguments": args}},
    ]
    p = subprocess.run([str(exe), "mcp", "--automation-read-root", str(read),
                        "--automation-write-root", str(write)],
                       input=("\n".join(map(json.dumps, request))+"\n").encode("utf-8"),
                       capture_output=True, timeout=30, check=True)
    rows = [json.loads(line) for line in p.stdout.decode("utf-8").splitlines()]
    if len(rows) != 2 or any(not isinstance(x, dict) for x in rows):
        raise ValueError("unexpected response count or shape")
    replies = {x["id"]: x for x in rows}
    if set(replies) != {1, 2}:
        raise ValueError("unexpected response IDs")
    init = replies[1]["result"]
    if init["protocolVersion"] != "2025-03-26":
        raise ValueError("unsupported protocol")
    reply = replies[2]
    if "error" in reply:
        return False, reply["error"]
    res = reply["result"]
    return not res["isError"], json.loads(res["content"][0]["text"])

def main():
    p = argparse.ArgumentParser(description=__doc__)
    for arg in ("exe", "read-root", "write-root", "output-dir"):
        p.add_argument("--"+arg, required=True, type=Path)
    p.add_argument("--target-slug", required=True)
    p.add_argument("--selections-json-stdin", action="store_true", help="Read a JSON array of selection paths from stdin instead of argv")
    p.add_argument("selections", nargs="*")
    a = p.parse_args()
    if a.selections_json_stdin:
        if a.selections:
            p.error("choose selection arguments or --selections-json-stdin, not both")
        values = json.loads(sys.stdin.buffer.read().decode("utf-8"))
        if not isinstance(values, list) or not values or any(not isinstance(v, str) or not v for v in values):
            p.error("stdin must contain a nonempty JSON array of selection path strings")
        a.selections = values
    elif not a.selections:
        p.error("provide selection arguments or --selections-json-stdin")
    exe = a.exe.resolve(strict=True)
    read = a.read_root.resolve(strict=True)
    write = a.write_root.resolve(strict=True)
    if read == write or not read.is_dir() or not write.is_dir():
        p.error("choose distinct existing read/write roots")
    ok, intake = invoke(exe, read, write, "project_intake",
                        {"selections": [str(Path(s).absolute()) for s in a.selections]})
    report = {"schema": "slicecraft.lab.intake-output-preview.v1",
              "notice": "Metadata/name preview only; no content validation, reservation or conversion.",
              "intake_ok": ok, "intake": intake, "output_plan_ok": None, "output_plan": None}
    if not ok:
        print(json.dumps(report))
        return 2
    sources = [x["canonical_path"] for x in intake["items"] if x["status"] == "accepted"]
    if sources:
        try:
            ok, plan = invoke(exe, read, write, "project_output_plan",
                              {"sources": sources, "output_dir": str(a.output_dir.absolute()),
                               "target_slug": a.target_slug})
        except (OSError, ValueError, KeyError, TypeError, IndexError, subprocess.SubprocessError) as e:
            report["output_plan_error"] = {"code": "output_plan_transport_failed", "message": str(e)}
            print(json.dumps(report))
            print(json.dumps({"code": "preview_transport_failed", "message": str(e)}), file=sys.stderr)
            return 1
        report.update(output_plan_ok=ok, output_plan=plan)
    print(json.dumps(report))
    complete = bool(sources) and report["output_plan_ok"] and not report["output_plan"]["rejected"]
    return 0 if complete and all(x["status"] in ("accepted", "duplicate") for x in intake["items"]) else 2

if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, ValueError, KeyError, TypeError, IndexError, subprocess.SubprocessError) as e:
        print(json.dumps({"code": "preview_transport_failed", "message": str(e)}), file=sys.stderr)
        sys.exit(1)