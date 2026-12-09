"""Schema-only serde comparison; no transport, agent process or LLM."""
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import statistics
import subprocess

root=Path(__file__).resolve().parents[3]
base=root/'test-results/sdk-performance/schema'
output=base/'results.json'
clients={name:base/f'{name}-target/release/acp-schema-bench' for name in ['ours','official']}
iterations=100000

def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()

report={
 'status':'running','date':'2026-11-16','started_at':datetime.now(timezone.utc).isoformat(),
 'repository':'https://github.com/agentclientprotocol/agent-client-protocol',
 'repository_commit':'13b765828f961812f0c78ae577220e994209fa2f',
 'official_schema_version':'1.18.0','ours_version':'0.1.0',
 'method':{'iterations_per_operation':iterations,'warmup_pairs':2,'measured_pairs':8,
           'same_payload_bytes':True,'same_rust_source':True,'separate_feature_graphs':True,
           'feature_reason':'Official serde_json preserve_order must not silently change our normal dependency features through Cargo unification.',
           'official_schemars':False,
           'limits':'Serde only; no transport/runtime/FFI/LLM. Types differ in breadth, validation and optional-field omission. Extra emitted fields/bytes are reported, not hidden.'},
 'source_sha256':{str(p.relative_to(root)):sha(p) for p in [root/'src/schema.rs',root/'benchmarks/acp/schema/src/main.rs',root/'benchmarks/acp/schema/Cargo.toml',root/'benchmarks/acp/schema/Cargo.lock',Path(__file__),*sorted((root/'benchmarks/acp/schema/payloads').glob('*.json'))]},
 'binaries':{name:sha(p) for name,p in clients.items()},'runs':[],'summary':{},
}
output.parent.mkdir(parents=True,exist_ok=True)

def save():
    output.write_text(json.dumps(report,indent=2)+'\n')

save()
try:
 for case in ['text','tool','permission']:
  payload=root/f'benchmarks/acp/schema/payloads/{case}.json'
  for pair in range(10):
   order=list(clients)
   if pair%2:order.reverse()
   for mode in order:
    raw=subprocess.check_output([str(clients[mode]),case,str(payload),str(iterations)],text=True,cwd=root,timeout=60)
    row=json.loads(raw)
    assert row['client']==mode and row['roundtrip_fields_preserved']
    row.update(pair=pair,warmup=pair<2)
    report['runs'].append(row);save()
  report['summary'][case]={}
  for mode in clients:
   rows=[r for r in report['runs'] if r['scenario']==case and r['client']==mode and not r['warmup']]
   report['summary'][case][mode]={key:statistics.median(r[key] for r in rows) for key in ['decode_ms','encode_ms','input_bytes','output_bytes']}
   report['summary'][case][mode]['samples']=len(rows)
  print(case,json.dumps(report['summary'][case]),flush=True)
 report['compatibility_probes']=[]
 for case,kind in [('text-meta','text'),('permission-meta','permission')]:
  payload=root/f'benchmarks/acp/schema/payloads/{case}.json'
  for mode in clients:
   row=json.loads(subprocess.check_output([str(clients[mode]),kind,str(payload),'0'],text=True,cwd=root,timeout=10))
   row['probe']=case
   report['compatibility_probes'].append(row)
 report['performance_cases_passed']=True
 report['status']='completed_with_compatibility_gaps' if any(not r['roundtrip_fields_preserved'] for r in report['compatibility_probes']) else 'passed'
except BaseException as error:
 report['status']='failed';report['error']=str(error);raise
finally:
 report['finished_at']=datetime.now(timezone.utc).isoformat();save()
print(output)
