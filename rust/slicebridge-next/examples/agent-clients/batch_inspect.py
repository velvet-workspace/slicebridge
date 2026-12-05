"""SliceCraft LAB batch inspection; read-only project_inspect via MCP."""
import argparse, json, subprocess, sys
from pathlib import Path

def main():
    p=argparse.ArgumentParser(description=__doc__)
    for name in ("exe","read-root","write-root"):
        p.add_argument("--"+name, required=True, type=Path)
    p.add_argument("--sources-json-stdin", action="store_true", help="Read a JSON array of source paths from stdin instead of argv")
    p.add_argument("sources", nargs="*", type=Path)
    a=p.parse_args()
    if a.sources_json_stdin:
        if a.sources:
            p.error("choose source arguments or --sources-json-stdin, not both")
        values=json.loads(sys.stdin.buffer.read().decode("utf-8"))
        if not isinstance(values,list) or not values or any(not isinstance(v,str) or not v for v in values):
            p.error("stdin must contain a nonempty JSON array of source path strings")
        a.sources=[Path(v) for v in values]
    elif not a.sources:
        p.error("provide source arguments or --sources-json-stdin")
    read,write=a.read_root.resolve(strict=True),a.write_root.resolve(strict=True)
    if not read.is_dir() or not write.is_dir() or read==write:
        p.error("choose distinct existing directories")
    def req(i,method,params):
        return dict(jsonrpc="2.0",id=i,method=method,params=params)
    requests=[req(1,"initialize",dict(protocolVersion="2025-03-26",capabilities={},
                 clientInfo=dict(name="slicecraft-batch-inspect",version="1"))),
              dict(jsonrpc="2.0",method="notifications/initialized")]
    requests += [req(i,"tools/call",dict(name="project_inspect",arguments=dict(source=str(s.absolute()))))
                 for i,s in enumerate(a.sources,2)]
    proc=subprocess.run([str(a.exe.resolve(strict=True)),"mcp","--automation-read-root",str(read),
                         "--automation-write-root",str(write)],input=("\n".join(map(json.dumps,requests))+"\n").encode("utf-8"),
                        capture_output=True,timeout=60,check=True)
    replies={}
    for line in proc.stdout.decode("utf-8").splitlines():
        r=json.loads(line)
        if r["id"] in replies: raise RuntimeError("duplicate response ID")
        replies[r["id"]]=r
    if set(replies)!=set(range(1,len(a.sources)+2)): raise RuntimeError("unexpected response IDs")
    init=replies[1]["result"]
    if init["protocolVersion"]!="2025-03-26": raise RuntimeError("unsupported protocol")
    items=[]
    for i,s in enumerate(a.sources,2):
        r=replies[i]
        if "error" in r:
            items.append(dict(source=str(s),ok=False,error=r["error"]))
            continue
        res=r["result"]; ok=not res["isError"]
        items.append({"source":str(s),"ok":ok,("facts" if ok else "error"):json.loads(res["content"][0]["text"])})
    n=sum(x["ok"] for x in items)
    print(json.dumps(dict(schema="slicecraft.lab.batch-inspection.v1",server=init["serverInfo"],
                         total=len(items),succeeded=n,failed=len(items)-n,items=items)))
    return 0 if n==len(items) else 2

if __name__=="__main__":
    try: sys.exit(main())
    except (OSError, ValueError, KeyError, RuntimeError, subprocess.SubprocessError) as e:
        print(json.dumps(dict(code="inspection_transport_failed",message=str(e))),file=sys.stderr)
        sys.exit(1)