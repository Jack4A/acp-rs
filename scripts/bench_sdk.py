"""Measure our client; optionally compare an external, already built reference binary.

No reference SDK is imported, downloaded or linked into this project.
"""
import argparse
import hashlib
import json
import os
import pathlib
import statistics
import subprocess
import time

root = pathlib.Path(__file__).resolve().parents[1]
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--reference', type=pathlib.Path,
                    help='External historical bench_client binary with official mode and sibling bench_peer')
args = parser.parse_args()
binaries = {'ours': root / 'target/release/examples/bench_client'}
if args.reference:
    binaries['official'] = args.reference.resolve(strict=True)
runs = []
peer = binaries.get('official', binaries['ours']).with_name('bench_peer')
env = dict(os.environ, AGENT_BENCH_PEER=str(peer))
out = root / 'test-results/zero-acp-benchmark.json'
out.parent.mkdir(exist_ok=True)
out.write_text(json.dumps({'status': 'running', 'started_at': time.time()}) + '\n')
for scenario, rounds, chunks in [('roundtrip', 5000, 1), ('streaming', 500, 128)]:
    for pair in range(12):
        order = list(binaries)
        if pair % 2:
            order.reverse()
        for mode in order:
            try:
                result = subprocess.run([str(binaries[mode]), mode, str(rounds), str(chunks)],
                                        cwd=root, env=env, capture_output=True, text=True,
                                        check=True, timeout=60)
            except (subprocess.CalledProcessError, subprocess.TimeoutExpired) as error:
                out.write_text(json.dumps({'status': 'failed', 'error': str(error), 'runs': runs}) + '\n')
                raise
            row = json.loads(result.stdout)
            assert row['events'] == rounds * chunks and row['bytes'] == rounds * chunks * 64
            row.update(scenario=scenario, pair=pair, warmup=pair < 2)
            runs.append(row)
summary = {}
for scenario in ['roundtrip', 'streaming']:
    summary[scenario] = {}
    for mode in binaries:
        rows = [r for r in runs if r['scenario'] == scenario and r['client'] == mode and not r['warmup']]
        summary[scenario][mode] = {k: statistics.median(r[k] for r in rows) for k in [
            'prompt_wall_ms', 'prompt_cpu_ms', 'peak_client_rss_mib', 'turn_p50_us',
            'turn_p95_us', 'events_per_second', 'initialization_ms']}

def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()

report = {
    'status': 'passed',
    'date': time.strftime('%Y-%m-%d'), 'client_threads': 2,
    'reference': {'kind': 'external prebuilt historical baseline', 'official_sdk': '5.0.0',
                  'schema': '1.15.1', 'rebuilt_this_run': False} if args.reference else None,
    'limitations': 'Protocol-client overhead on local fixed stdio peer. No LLM, native driver or quality claim. '
                   'Reference binary is archived outside the crate and is not a project dependency.',
    'samples_per_client_per_scenario': 10, 'warmup_pairs': 2,
    'binaries': {k: {'path': str(p), 'sha256': sha(p), 'peer_sha256': sha(peer)}
                 for k, p in binaries.items()},
    'source_sha256': {str(p.relative_to(root)): sha(p) for p in [
        *sorted((root / 'src').rglob('*.rs')), root / 'Cargo.lock',
        root / 'examples/bench_client.rs', root / 'examples/bench_peer.rs']},
    'summary': summary, 'runs': runs,
}
out.write_text(json.dumps(report, indent=2) + '\n')
print(json.dumps(summary, indent=2))
