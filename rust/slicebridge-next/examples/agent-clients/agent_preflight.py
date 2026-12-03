import argparse,json,subprocess,sys
from pathlib import Path

def invoke(name,args):
    p=subprocess.run([sys.executable,str(Path(__file__).resolve().parent/name),*args],capture_output=True,text=True,encoding='utf-8',timeout=90)
    if p.returncode not in (0,2) or not p.stdout.strip(): raise RuntimeError(name+': '+p.stderr)
    return p.returncode,json.loads(p.stdout)

def main():
    p=argparse.ArgumentParser(description='Read-only intake, name preview and content inspection')
    for k in ('exe','read-root','write-root','output-dir','target-slug'): p.add_argument('--'+k,required=True)
    p.add_argument('selections',nargs='+')
    a=p.parse_args()
    common=['--exe',a.exe,'--read-root',a.read_root,'--write-root',a.write_root]
    rc,preview=invoke('plan_intake.py',common+['--output-dir',a.output_dir,'--target-slug',a.target_slug,*a.selections])
    sources=[x['canonical_path'] for x in preview['intake']['items'] if x['status']=='accepted'] if preview['intake_ok'] else []
    try:
        irc,inspection=invoke('batch_inspect.py',common+sources) if sources else (2,None)
    except (OSError,ValueError,KeyError,TypeError,RuntimeError,subprocess.SubprocessError) as e:
        error=dict(code='inspection_transport_failed',message=str(e))
        print(json.dumps(dict(schema='slicecraft.lab.agent-preflight.v1',notice='Inspection and name suggestions only; not conversion compatibility or reservation.',complete=False,preview=preview,inspection=None,inspection_error=error)))
        print(json.dumps(dict(code='preflight_failed',message=str(e))),file=sys.stderr)
        return 1
    complete=rc==0 and irc==0
    print(json.dumps(dict(schema='slicecraft.lab.agent-preflight.v1',notice='Inspection and name suggestions only; not conversion compatibility or reservation.',complete=complete,preview=preview,inspection=inspection)))
    return 0 if complete else 2

if __name__=='__main__':
    try: sys.exit(main())
    except (OSError,ValueError,KeyError,TypeError,RuntimeError,subprocess.SubprocessError) as e:
        print(json.dumps(dict(code='preflight_failed',message=str(e))),file=sys.stderr)
        sys.exit(1)
