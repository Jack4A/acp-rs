"""Direct official SDK versus Rust API + bridge; deterministic wire workload, zero LLM calls."""
import hashlib,json,os,pathlib,statistics,subprocess,time
root=pathlib.Path(__file__).resolve().parents[1]
cache=pathlib.Path(os.environ['AGENT_ACP_CACHE_DIR'])
sdk=cache/'claude-sdk-0.3.322'
fixture=root/'tests/support/native.py'
env=dict(os.environ,AGENT_BENCH_PEER=str(fixture),NATIVE_FIXTURE='claude')
commands={'direct-sdk':['node',str(root/'bridge/bench-sdk.mjs'),str(sdk),str(fixture)],
          'rust-sdk':[str(root/'target/release/examples/bench_client'),'claude']}
output=root/'test-results/claude-sdk-benchmark.json'
output.write_text(json.dumps({'status':'running','started_at':time.time()})+'\n')
runs=[]
try:
 for scenario,rounds,chunks in [('roundtrip',1000,1),('streaming',300,128)]:
  for pair in range(6):
   order=list(commands)
   if pair%2:order.reverse()
   for mode in order:
    p=subprocess.Popen([*commands[mode],str(rounds),str(chunks)],cwd=root,env=env,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
    peak=0; start=time.monotonic()
    while True:
     pid,status,usage=os.wait4(p.pid,os.WNOHANG)
     if pid:
      p.returncode=os.waitstatus_to_exitcode(status);break
     if time.monotonic()-start>60:
      p.kill();os.waitpid(p.pid,0);raise TimeoutError(mode)
     rows=subprocess.check_output(['ps','-axo','pid=,ppid=,rss='],text=True)
     processes=[tuple(map(int,line.split())) for line in rows.splitlines()]
     tree={p.pid}
     while True:
      found=tree|{pid for pid,parent,rss in processes if parent in tree}
      if found==tree:break
      tree=found
     peak=max(peak,sum(rss for pid,parent,rss in processes if pid in tree))
     time.sleep(.01)
    stdout,stderr=p.communicate()
    if p.returncode:raise RuntimeError(f'{mode}: {stderr[-3000:]}')
    row=json.loads(stdout);assert row['events']==rounds*chunks and row['bytes']==rounds*chunks*64
    row.update(client=mode,scenario=scenario,pair=pair,warmup=pair==0,
               process_tree_peak_rss_mib=peak/1024,process_tree_cpu_ms=(usage.ru_utime+usage.ru_stime)*1000)
    runs.append(row)
 summary={scenario:{mode:{key:statistics.median(r[key] for r in runs if r['scenario']==scenario and r['client']==mode and not r['warmup'])
               for key in ['prompt_wall_ms','events_per_second','process_tree_peak_rss_mib','process_tree_cpu_ms']}
               for mode in commands} for scenario in ['roundtrip','streaming']}
 report={'status':'passed','date':'2026-11-12','sdk':'@anthropic-ai/claude-agent-sdk@0.3.322',
   'warmup_pairs':1,'measured_pairs':5,'samples_are_deterministic_fixture_not_real_llm':True,
   'description':'Same official SDK + Python native-wire fixture; direct Node call vs Rust public API and persistent bridge. Peak RSS is sampled aggregate process-tree RSS, not unique physical memory. CPU/wall start-to-exit and prompt-only wall are different intervals.',
   'summary':summary,'runs':runs,'source_sha256':{str(p.relative_to(root)):hashlib.sha256(p.read_bytes()).hexdigest() for p in [root/'bridge/claude.mjs',root/'bridge/bench-sdk.mjs',fixture,root/'examples/bench_client.rs',root/'bridge/package-lock.json']}}
 output.write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(summary,indent=2))
except Exception as error:
 output.write_text(json.dumps({'status':'failed','error':str(error),'runs':runs},indent=2)+'\n');raise
