import argparse,json,subprocess,sys
from pathlib import Path

def invoke(name,args,allowed_codes=(0,2),stdin_json=None):
    p=subprocess.run([sys.executable,str(Path(__file__).resolve().parent/name),*args],capture_output=True,text=True,encoding='utf-8',timeout=90,input=None if stdin_json is None else json.dumps(stdin_json))
    if p.returncode not in allowed_codes or not p.stdout.strip(): raise RuntimeError(name+': '+p.stderr)
    result=json.loads(p.stdout)
    if p.returncode==1:
        if not (isinstance(result,dict) and result.get('schema')=='slicecraft.lab.intake-output-preview.v1' and result.get('intake_ok') is True and isinstance(result.get('intake'),dict) and result.get('output_plan') is None and (result.get('output_plan_error') or {}).get('code')=='output_plan_transport_failed'):
            raise RuntimeError(name+': '+p.stderr)
        if p.stderr: print(p.stderr,file=sys.stderr,end='')
    return p.returncode,result

def input_outcomes(preview,inspection):
    """Join existing receipts by canonical source, not by array position."""
    intake=preview['intake'] if preview['intake_ok'] else {}
    plan=preview.get('output_plan') if preview.get('output_plan_ok') else None
    planned={x['source']:x for x in (plan or {}).get('items',[])}
    inspected={x['source']:x for x in (inspection or {}).get('items',[])}
    rows=[]
    for item in intake.get('items',[]):
        source=item.get('canonical_path')
        status=item['status']
        naming=planned.get(source,{}) if status=='accepted' else {}
        facts=inspected.get(source,{}) if status=='accepted' else {}
        if status!='accepted':
            outcome='duplicate' if status=='duplicate' else 'intake_rejected'
        elif facts.get('ok') is False:
            outcome='inspection_failed'
        elif facts.get('ok') is not True:
            outcome='inspection_not_completed'
        elif naming.get('status')!='planned':
            outcome='name_not_planned'
        else:
            outcome='inspection_passed_name_planned'
        rows.append(dict(selection=item.get('selection'),candidate=item.get('candidate'),
                         canonical_path=source,intake_status=status,
                         output_plan_status=naming.get('status'),
                         proposed_destination=naming.get('destination') if naming.get('status')=='planned' else None,
                         inspection_ok=facts.get('ok'),outcome=outcome))
    return rows

def emit_report(preview,inspection,complete,**extra):
    print(json.dumps(dict(schema='slicecraft.lab.agent-preflight.v1',
                          notice='Inspection and name suggestions only; not conversion compatibility or reservation.',
                          complete=complete,preview=preview,inspection=inspection,
                          input_results=input_outcomes(preview,inspection),**extra)))

def main():
    p=argparse.ArgumentParser(description='Read-only intake, name preview and content inspection')
    for k in ('exe','read-root','write-root','output-dir','target-slug'): p.add_argument('--'+k,required=True)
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
    common=['--exe',a.exe,'--read-root',a.read_root,'--write-root',a.write_root]
    rc,preview=invoke('plan_intake.py',common+['--output-dir',a.output_dir,'--target-slug',a.target_slug,'--selections-json-stdin'],allowed_codes=(0,1,2),stdin_json=a.selections)
    if rc==1:
        emit_report(preview,None,False)
        return 1
    sources=[x['canonical_path'] for x in preview['intake']['items'] if x['status']=='accepted'] if preview['intake_ok'] else []
    try:
        irc,inspection=invoke('batch_inspect.py',common+['--sources-json-stdin'],stdin_json=sources) if sources else (2,None)
    except (OSError,ValueError,KeyError,TypeError,RuntimeError,subprocess.SubprocessError) as e:
        error=dict(code='inspection_transport_failed',message=str(e))
        emit_report(preview,None,False,inspection_error=error)
        print(json.dumps(dict(code='preflight_failed',message=str(e))),file=sys.stderr)
        return 1
    complete=rc==0 and irc==0
    emit_report(preview,inspection,complete)
    return 0 if complete else 2

if __name__=='__main__':
    try: sys.exit(main())
    except (OSError,ValueError,KeyError,TypeError,RuntimeError,subprocess.SubprocessError) as e:
        print(json.dumps(dict(code='preflight_failed',message=str(e))),file=sys.stderr)
        sys.exit(1)
